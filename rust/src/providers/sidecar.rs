use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Cursor, Read};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const STALE_AFTER: f64 = 8.0;
pub const BACKOFF: [f64; 4] = [1.0, 2.0, 5.0, 10.0];
pub const KILL_TIMEOUT: f64 = 5.0;
pub const SALIDA_ORDENADA: f64 = 3.0;
pub const DEFAULT_WARMUP: f64 = 25.0;
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const EVENT_MODIFY_STATE: u32 = 0x0002;
const WAIT_OBJECT_0: u32 = 0x0000_0000;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenEventW(
        dwDesiredAccess: u32,
        bInheritHandle: i32,
        lpName: *const u16,
    ) -> *mut std::ffi::c_void;
    fn SetEvent(hEvent: *mut std::ffi::c_void) -> i32;
    fn CloseHandle(hObject: *mut std::ffi::c_void) -> i32;
    fn WaitForSingleObject(hHandle: *mut std::ffi::c_void, dwMilliseconds: u32) -> u32;
}

/// Nombre del evento por proceso para que dos instancias no se frenen entre sí.
pub fn nombre_evento() -> String {
    format!("vmaxpanel-stop-{}", std::process::id())
}

fn senalar_evento_win32(nombre: &str) -> bool {
    let wide: Vec<u16> = nombre.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, wide.as_ptr());
        if h.is_null() {
            return false;
        }
        let ok = SetEvent(h) != 0;
        let _ = CloseHandle(h);
        ok
    }
}

/// Reloj virtual compartido para tests deterministas sin esperar tiempo real.
#[derive(Debug, Clone)]
pub struct VirtualClock {
    now_bits: Arc<AtomicU64>,
}

impl VirtualClock {
    pub fn new(initial: f64) -> Self {
        Self {
            now_bits: Arc::new(AtomicU64::new(initial.to_bits())),
        }
    }

    pub fn now(&self) -> f64 {
        f64::from_bits(self.now_bits.load(Ordering::SeqCst))
    }

    pub fn set(&self, t: f64) {
        self.now_bits.store(t.to_bits(), Ordering::SeqCst);
    }

    pub fn advance(&self, dt: f64) {
        let mut cur = self.now_bits.load(Ordering::SeqCst);
        loop {
            let next = (f64::from_bits(cur) + dt).to_bits();
            match self.now_bits.compare_exchange_weak(
                cur,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    }
}

impl Default for VirtualClock {
    fn default() -> Self {
        Self::new(1_000_000.0)
    }
}

/// Contrato de un proceso sidecar (real o falso para tests).
pub trait SidecarProcess: Send + Sync {
    fn take_stdout(&self) -> Option<Box<dyn BufRead + Send>>;

    fn poll(&self) -> Option<i32>;

    fn signal_stop(&self, event_name: &str) -> bool {
        senalar_evento_win32(event_name)
    }

    fn wait(&self, timeout_secs: f64) -> bool;

    fn terminate(&self);
}

/// Proceso real (`powershell.exe ... sensors.ps1`).
pub struct RealSidecarProcess {
    stdout: Mutex<Option<Box<dyn BufRead + Send>>>,
    child: Mutex<Child>,
}

impl RealSidecarProcess {
    pub fn spawn(script: &Path, event_name: &str) -> io::Result<Self> {
        let mut child = Command::new("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(script)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .stdin(Stdio::null())
            .env("VMAXPANEL_STOP_EVENT", event_name)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        let stdout = child
            .stdout
            .take()
            .map(|out| Box::new(BufReader::new(out)) as Box<dyn BufRead + Send>);
        Ok(Self {
            stdout: Mutex::new(stdout),
            child: Mutex::new(child),
        })
    }
}

impl SidecarProcess for RealSidecarProcess {
    fn take_stdout(&self) -> Option<Box<dyn BufRead + Send>> {
        self.stdout.lock().ok()?.take()
    }

    fn poll(&self) -> Option<i32> {
        let mut child = self.child.lock().ok()?;
        match child.try_wait() {
            Ok(Some(status)) => Some(status.code().unwrap_or(0)),
            _ => None,
        }
    }

    fn wait(&self, timeout_secs: f64) -> bool {
        let Ok(mut child) = self.child.lock() else {
            return false;
        };
        if matches!(child.try_wait(), Ok(Some(_))) {
            return true;
        }
        let ms = (timeout_secs.max(0.0) * 1000.0).round() as u32;
        let handle = child.as_raw_handle();
        let res = unsafe { WaitForSingleObject(handle, ms) };
        if res == WAIT_OBJECT_0 {
            let _ = child.try_wait();
            true
        } else {
            matches!(child.try_wait(), Ok(Some(_)))
        }
    }

    fn terminate(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
        }
    }
}

/// Pide al sidecar que cierre solo mediante el evento con nombre para que descargue el driver de LHM.
pub fn pedir_salida(proc: Option<&Arc<dyn SidecarProcess>>, nombre: &str, espera: f64) -> bool {
    let Some(proc) = proc else {
        return true;
    };
    if proc.poll().is_some() {
        return true;
    }
    if !proc.signal_stop(nombre) {
        return false;
    }
    proc.wait(espera)
}

/// Pide salida ordenada (3 s) y si no alcanza fuerza TerminateProcess y cosecha el proceso.
pub fn kill_proc(proc: Option<&Arc<dyn SidecarProcess>>, nombre: &str) {
    let Some(proc) = proc else {
        return;
    };
    if pedir_salida(Some(proc), nombre, SALIDA_ORDENADA) {
        return;
    }
    proc.terminate();
    let _ = proc.wait(KILL_TIMEOUT);
}

struct BlockingAfterLinesReader {
    cursor: Cursor<Vec<u8>>,
    state: Arc<(Mutex<bool>, Condvar)>,
}

impl Read for BlockingAfterLinesReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.cursor.read(buf)?;
        if n > 0 {
            return Ok(n);
        }
        // Simula a sensors.ps1 vivo en su while($true) hasta que lo terminan.
        let (lock, cv) = &*self.state;
        let mut terminated = lock.lock().unwrap();
        let deadline = Duration::from_secs(10);
        while !*terminated {
            let (guard, timeout) = cv.wait_timeout(terminated, deadline).unwrap();
            terminated = guard;
            if timeout.timed_out() {
                break;
            }
        }
        Ok(0)
    }
}

struct FakeProcInner {
    stdout: Mutex<Option<Box<dyn BufRead + Send>>>,
    terminated: AtomicBool,
    waited: AtomicBool,
    event_signaled: AtomicBool,
    ignore_stop_event: bool,
    clock: Option<VirtualClock>,
    term_signal: Arc<(Mutex<bool>, Condvar)>,
}

/// Proceso falso inyectable para tests (nunca lanza powershell.exe real).
#[derive(Clone)]
pub struct FakeProc {
    inner: Arc<FakeProcInner>,
}

impl FakeProc {
    pub fn new<I, S>(lines: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut text = String::new();
        for l in lines {
            text.push_str(l.as_ref());
            text.push('\n');
        }
        let reader: Box<dyn BufRead + Send> = Box::new(Cursor::new(text.into_bytes()));
        Self {
            inner: Arc::new(FakeProcInner {
                stdout: Mutex::new(Some(reader)),
                terminated: AtomicBool::new(false),
                waited: AtomicBool::new(false),
                event_signaled: AtomicBool::new(false),
                ignore_stop_event: false,
                clock: None,
                term_signal: Arc::new((Mutex::new(false), Condvar::new())),
            }),
        }
    }

    /// Proceso falso que acepta la señal del evento pero no sale hasta TerminateProcess.
    pub fn ignoring_stop_event<I, S>(lines: I, clock: VirtualClock) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut text = String::new();
        for l in lines {
            text.push_str(l.as_ref());
            text.push('\n');
        }
        let term_signal = Arc::new((Mutex::new(false), Condvar::new()));
        let reader: Box<dyn BufRead + Send> = Box::new(BufReader::new(BlockingAfterLinesReader {
            cursor: Cursor::new(text.into_bytes()),
            state: term_signal.clone(),
        }));
        Self {
            inner: Arc::new(FakeProcInner {
                stdout: Mutex::new(Some(reader)),
                terminated: AtomicBool::new(false),
                waited: AtomicBool::new(false),
                event_signaled: AtomicBool::new(false),
                ignore_stop_event: true,
                clock: Some(clock),
                term_signal,
            }),
        }
    }

    pub fn terminated(&self) -> bool {
        self.inner.terminated.load(Ordering::SeqCst)
    }

    pub fn waited(&self) -> bool {
        self.inner.waited.load(Ordering::SeqCst)
    }

    pub fn event_signaled(&self) -> bool {
        self.inner.event_signaled.load(Ordering::SeqCst)
    }
}

impl SidecarProcess for FakeProc {
    fn take_stdout(&self) -> Option<Box<dyn BufRead + Send>> {
        self.inner.stdout.lock().ok()?.take()
    }

    fn poll(&self) -> Option<i32> {
        if self.terminated() && self.waited() {
            Some(0)
        } else {
            None
        }
    }

    fn signal_stop(&self, _event_name: &str) -> bool {
        if self.inner.ignore_stop_event {
            self.inner.event_signaled.store(true, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    fn wait(&self, timeout_secs: f64) -> bool {
        if self.inner.ignore_stop_event && !self.terminated() {
            if let Some(ref clock) = self.inner.clock {
                clock.advance(timeout_secs);
            }
            return false;
        }
        self.inner.waited.store(true, Ordering::SeqCst);
        true
    }

    fn terminate(&self) {
        self.inner.terminated.store(true, Ordering::SeqCst);
        let (lock, cv) = &*self.inner.term_signal;
        if let Ok(mut term) = lock.lock() {
            *term = true;
            cv.notify_all();
        }
    }
}

type SpawnFn = Box<dyn FnMut() -> io::Result<Arc<dyn SidecarProcess>> + Send>;

struct SidecarState {
    proc: Option<Arc<dyn SidecarProcess>>,
    data: serde_json::Value,
    last: Option<f64>,
    caps_override: Option<BTreeMap<String, bool>>,
    clock: Option<VirtualClock>,
}

struct SidecarCore {
    script: PathBuf,
    event_name: String,
    spawn: Mutex<SpawnFn>,
    restart: AtomicBool,
    backoff: Mutex<Vec<f64>>,
    state: Mutex<SidecarState>,
    stop_state: (Mutex<bool>, Condvar),
    ready_state: (Mutex<bool>, Condvar),
    thread_done: (Mutex<bool>, Condvar),
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl SidecarCore {
    fn now(&self) -> f64 {
        if let Some(ref clock) = self.state.lock().unwrap().clock {
            return clock.now();
        }
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64()
    }

    fn is_stopped(&self) -> bool {
        *self.stop_state.0.lock().unwrap()
    }

    fn signal_stop_flag(&self) {
        let mut s = self.stop_state.0.lock().unwrap();
        *s = true;
        self.stop_state.1.notify_all();
    }

    fn wait_stop(&self, secs: f64) -> bool {
        let (lock, cv) = &self.stop_state;
        let stopped = lock.lock().unwrap();
        if *stopped {
            return true;
        }
        if secs <= 0.0 {
            return *stopped;
        }
        let dur = Duration::from_secs_f64(secs);
        let (guard, _) = cv.wait_timeout(stopped, dur).unwrap();
        *guard
    }

    fn set_ready(&self) {
        let mut r = self.ready_state.0.lock().unwrap();
        *r = true;
        self.ready_state.1.notify_all();
    }

    fn close(&self) {
        self.signal_stop_flag();
        let proc = self.state.lock().unwrap().proc.clone();
        // Se mata fuera del lock porque wait() bloquea y caps()/namespace() usan el mismo lock.
        kill_proc(proc.as_ref(), &self.event_name);

        let same_thread = {
            let guard = self.thread.lock().unwrap();
            guard
                .as_ref()
                .is_some_and(|h| h.thread().id() == thread::current().id())
        };
        if same_thread {
            return;
        }

        let (done_lock, done_cv) = &self.thread_done;
        let mut done = done_lock.lock().unwrap();
        let timeout = Duration::from_secs_f64(KILL_TIMEOUT);
        while !*done {
            let (guard, res) = done_cv.wait_timeout(done, timeout).unwrap();
            done = guard;
            if res.timed_out() {
                break;
            }
        }
        if *done {
            if let Some(handle) = self.thread.lock().unwrap().take() {
                let _ = handle.join();
            }
        }
    }
}

struct CloseOnDrop(Arc<SidecarCore>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        self.0.close();
    }
}

#[derive(Clone)]
pub struct SidecarClient {
    core: Arc<SidecarCore>,
    _drop_guard: Arc<CloseOnDrop>,
}

impl From<&SidecarClient> for SidecarClient {
    fn from(c: &SidecarClient) -> Self {
        c.clone()
    }
}

impl SidecarClient {
    pub fn new(script: impl Into<PathBuf>) -> Self {
        let script = script.into();
        let script_for_spawn = script.clone();
        let event_name = nombre_evento();
        let event_for_spawn = event_name.clone();
        Self::build(
            script,
            event_name,
            Box::new(move || {
                let proc = RealSidecarProcess::spawn(&script_for_spawn, &event_for_spawn)?;
                Ok(Arc::new(proc))
            }),
            true,
        )
    }

    pub fn with_spawn<F>(script: impl Into<PathBuf>, mut spawn: F) -> Self
    where
        F: FnMut() -> Arc<dyn SidecarProcess> + Send + 'static,
    {
        Self::build(
            script.into(),
            nombre_evento(),
            Box::new(move || Ok(spawn())),
            true,
        )
    }

    fn build(script: PathBuf, event_name: String, spawn: SpawnFn, restart: bool) -> Self {
        let core = Arc::new(SidecarCore {
            script,
            event_name,
            spawn: Mutex::new(spawn),
            restart: AtomicBool::new(restart),
            backoff: Mutex::new(BACKOFF.to_vec()),
            state: Mutex::new(SidecarState {
                proc: None,
                data: serde_json::json!({}),
                last: None,
                caps_override: None,
                clock: None,
            }),
            stop_state: (Mutex::new(false), Condvar::new()),
            ready_state: (Mutex::new(false), Condvar::new()),
            thread_done: (Mutex::new(true), Condvar::new()),
            thread: Mutex::new(None),
        });
        let drop_guard = Arc::new(CloseOnDrop(core.clone()));
        Self {
            core,
            _drop_guard: drop_guard,
        }
    }

    pub fn with_restart(self, restart: bool) -> Self {
        self.core.restart.store(restart, Ordering::SeqCst);
        self
    }

    pub fn with_clock(self, clock: VirtualClock) -> Self {
        self.core.state.lock().unwrap().clock = Some(clock);
        self
    }

    pub fn set_backoff(&self, backoff: &[f64]) {
        *self.core.backoff.lock().unwrap() = backoff.to_vec();
    }

    pub fn set_time(&self, now: f64) {
        let mut state = self.core.state.lock().unwrap();
        if let Some(ref clock) = state.clock {
            clock.set(now);
        } else {
            state.clock = Some(VirtualClock::new(now));
        }
    }

    pub fn set_caps(&self, caps: BTreeMap<String, bool>) {
        self.core.state.lock().unwrap().caps_override = Some(caps);
    }

    pub fn script(&self) -> &Path {
        &self.core.script
    }

    pub fn start(&self) -> Self {
        let mut thread_slot = self.core.thread.lock().unwrap();
        if thread_slot.is_some() {
            return self.clone();
        }
        *self.core.thread_done.0.lock().unwrap() = false;
        let core = self.core.clone();
        let handle = thread::Builder::new()
            .name("vmaxpanel-sidecar".into())
            .spawn(move || run_loop(core))
            .expect("no se pudo crear el hilo del sidecar");
        *thread_slot = Some(handle);
        self.clone()
    }

    pub fn wait_ready(&self, timeout: f64) -> bool {
        let (lock, cv) = &self.core.ready_state;
        let ready = lock.lock().unwrap();
        if *ready {
            return true;
        }
        if timeout <= 0.0 {
            return *ready;
        }
        let dur = Duration::from_secs_f64(timeout);
        let (guard, _) = cv.wait_timeout(ready, dur).unwrap();
        *guard
    }

    pub fn fresh(&self) -> bool {
        let now = self.core.now();
        let last = self.core.state.lock().unwrap().last;
        last.is_some_and(|t| now - t < STALE_AFTER)
    }

    pub fn caps(&self) -> BTreeMap<String, bool> {
        let state = self.core.state.lock().unwrap();
        if let Some(ref over) = state.caps_override {
            return over.clone();
        }
        let mut out = BTreeMap::new();
        if let Some(obj) = state.data.get("caps").and_then(|v| v.as_object()) {
            for (k, v) in obj {
                let b = v.as_bool().unwrap_or_else(|| !v.is_null());
                out.insert(k.clone(), b);
            }
        }
        out
    }

    pub fn namespace(&self, name: &str) -> serde_json::Value {
        let state = self.core.state.lock().unwrap();
        match state.data.get(name) {
            Some(v) if v.is_object() => v.clone(),
            _ => serde_json::json!({}),
        }
    }

    pub fn close(&self) {
        self.core.close();
    }

    pub fn is_thread_alive(&self) -> bool {
        !*self.core.thread_done.0.lock().unwrap()
    }
}

fn run_loop(core: Arc<SidecarCore>) {
    struct FinishGuard(Arc<SidecarCore>);
    impl Drop for FinishGuard {
        fn drop(&mut self) {
            let mut done = self.0.thread_done.0.lock().unwrap();
            *done = true;
            self.0.thread_done.1.notify_all();
        }
    }
    let _finish = FinishGuard(core.clone());

    let mut attempt: usize = 0;
    while !core.is_stopped() {
        let spawned = {
            let mut spawner = core.spawn.lock().unwrap();
            catch_unwind(AssertUnwindSafe(|| (spawner)()))
        };
        let proc = match spawned {
            Ok(Ok(p)) => Some(p),
            _ => None,
        };

        // Cada pasada mata y cosecha su propio proceso al salir, como el finally de Python.
        struct ProcGuard {
            proc: Option<Arc<dyn SidecarProcess>>,
            event_name: String,
        }
        impl Drop for ProcGuard {
            fn drop(&mut self) {
                kill_proc(self.proc.as_ref(), &self.event_name);
            }
        }
        let _proc_guard = ProcGuard {
            proc: proc.clone(),
            event_name: core.event_name.clone(),
        };

        if let Some(ref p) = proc {
            {
                let mut state = core.state.lock().unwrap();
                state.proc = Some(p.clone());
            }
            if core.is_stopped() {
                // Si close() corrió mientras spawneaba, el guard mata este proceso recién creado.
                return;
            }
            if let Some(mut reader) = p.take_stdout() {
                let mut buf = Vec::new();
                loop {
                    if core.is_stopped() {
                        break;
                    }
                    buf.clear();
                    match reader.read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    if core.is_stopped() {
                        break;
                    }
                    let line_cow = String::from_utf8_lossy(&buf);
                    let line = line_cow.trim();
                    if !line.starts_with('{') {
                        continue;
                    }
                    let Some(parsed) = parse_line(line) else {
                        continue;
                    };
                    if !parsed.is_object() {
                        continue;
                    }
                    {
                        let now = core.now();
                        let mut state = core.state.lock().unwrap();
                        state.data = parsed;
                        state.last = Some(now);
                    }
                    core.set_ready();
                    attempt = 0;
                }
            }
        }

        drop(_proc_guard);

        if !core.restart.load(Ordering::SeqCst) || core.is_stopped() {
            return;
        }
        let delay = {
            let backoff = core.backoff.lock().unwrap();
            if backoff.is_empty() {
                0.0
            } else {
                backoff[attempt.min(backoff.len() - 1)]
            }
        };
        if core.wait_stop(delay) {
            return;
        }
        attempt += 1;
    }
}

/// Parsea una línea del sidecar. PowerShell 5.1 escribe `NaN` e `Infinity` sueltos cuando un
/// sensor devuelve eso, y `json.loads` de Python los acepta; `serde_json` no. Sin esto, un solo
/// sensor en NaN tira la línea entera y se pierden todas las métricas del sidecar. Se cambian
/// por `null` (métrica ausente, "--" en el panel) fuera de las cadenas y se vuelve a parsear.
pub(crate) fn parse_line(line: &str) -> Option<serde_json::Value> {
    if let Ok(v) = serde_json::from_str(line) {
        return Some(v);
    }
    let mut out = String::with_capacity(line.len());
    let mut in_str = false;
    let mut escaped = false;
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        if in_str {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            rest = &rest[c.len_utf8()..];
            continue;
        }
        if c == '"' {
            in_str = true;
        }
        let token = ["-Infinity", "Infinity", "NaN"].into_iter().find(|t| rest.starts_with(t));
        if let Some(t) = token {
            out.push_str("null");
            rest = &rest[t.len()..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    serde_json::from_str(&out).ok()
}

#[cfg(test)]
mod tests_parse_line {
    use super::parse_line;

    #[test]
    fn nan_e_infinity_de_powershell_no_tiran_la_linea() {
        let v = parse_line(r#"{"c":Infinity,"d":-Infinity,"b":NaN,"a":1.5,"s":"NaN y Infinity"}"#)
            .expect("la línea tiene que parsear");
        assert!(v["b"].is_null() && v["c"].is_null() && v["d"].is_null());
        assert_eq!(v["a"], 1.5);
        assert_eq!(v["s"], "NaN y Infinity");
    }

    #[test]
    fn una_linea_rota_sigue_descartandose() {
        assert!(parse_line(r#"{"a":1"#).is_none());
    }
}
