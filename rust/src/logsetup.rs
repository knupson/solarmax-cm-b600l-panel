use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::Path,
    sync::{Mutex, mpsc},
    time::Duration,
};

pub struct Tee<W, S> {
    file: W,
    stream: Option<S>,
}
impl<W: Write, S: Write> Tee<W, S> {
    pub fn new(file: W, stream: Option<S>) -> Self {
        Self { file, stream }
    }
}
impl<W: Write, S: Write> Write for Tee<W, S> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.file.write_all(bytes)?;
        self.file.flush()?;
        if let Some(stream) = &mut self.stream {
            let _ = stream.write_all(bytes);
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()?;
        if let Some(stream) = &mut self.stream {
            let _ = stream.flush();
        }
        Ok(())
    }
}

pub fn run_with_log<T>(path: Option<&Path>, f: impl FnOnce() -> T) -> io::Result<T> {
    let Some(path) = path else {
        return Ok(f());
    };
    // Los handles estándar pertenecen al proceso, por eso no se superponen sesiones.
    static ACTIVE: Mutex<()> = Mutex::new(());
    let _active = ACTIVE.try_lock().map_err(|_| {
        io::Error::new(
            io::ErrorKind::WouldBlock,
            "ya hay una redirección de log activa",
        )
    })?;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    let mut redirect = Redirect::start(file)?;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    if let Err(payload) = &result {
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("panic sin texto");
        // Se guarda antes de restaurar stderr, igual que el traceback de Python.
        let _ = writeln!(
            io::stderr(),
            "panic: {message}\n{}",
            std::backtrace::Backtrace::force_capture()
        );
    }
    let finish = redirect.finish();
    drop(_active);
    match result {
        Ok(value) => {
            finish?;
            Ok(value)
        }
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

type Handle = *mut std::ffi::c_void;
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetStdHandle(which: u32) -> Handle;
    fn SetStdHandle(which: u32, handle: Handle) -> i32;
    fn GetConsoleMode(handle: Handle, mode: *mut u32) -> i32;
    fn WriteConsoleW(
        handle: Handle,
        buffer: *const u16,
        size: u32,
        written: *mut u32,
        reserved: *mut std::ffi::c_void,
    ) -> i32;
    fn CreatePipe(
        read: *mut Handle,
        write: *mut Handle,
        attributes: *const std::ffi::c_void,
        size: u32,
    ) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn PeekNamedPipe(
        pipe: Handle,
        buffer: *mut u8,
        size: u32,
        read: *mut u32,
        available: *mut u32,
        remaining: *mut u32,
    ) -> i32;
    fn ReadFile(
        handle: Handle,
        buffer: *mut u8,
        size: u32,
        read: *mut u32,
        overlapped: *mut std::ffi::c_void,
    ) -> i32;
    fn WriteFile(
        handle: Handle,
        buffer: *const u8,
        size: u32,
        written: *mut u32,
        overlapped: *mut std::ffi::c_void,
    ) -> i32;
}
const STDOUT: u32 = -11i32 as u32;
const STDERR: u32 = -12i32 as u32;

struct OwnedHandle(Handle);
// Cada handle de pipe se transfiere a un solo hilo y se cierra al salir.
unsafe impl Send for OwnedHandle {}
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (std::ptr::null_mut(), std::ptr::null_mut());
    if unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((OwnedHandle(read), OwnedHandle(write)))
}

struct Console {
    handle: usize,
    unicode: bool,
    pending: Vec<u8>,
}
impl Console {
    fn new(handle: usize) -> Self {
        let mut mode = 0;
        Self {
            handle,
            unicode: unsafe { GetConsoleMode(handle as Handle, &mut mode) } != 0,
            pending: Vec::new(),
        }
    }

    fn emit(&mut self, count: usize) -> io::Result<()> {
        let wide: Vec<_> = String::from_utf8_lossy(&self.pending[..count])
            .encode_utf16()
            .collect();
        let mut offset = 0;
        while offset < wide.len() {
            let mut written = 0;
            if unsafe {
                WriteConsoleW(
                    self.handle as Handle,
                    wide[offset..].as_ptr(),
                    (wide.len() - offset) as u32,
                    &mut written,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            if written == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            offset += written as usize;
        }
        self.pending.drain(..count);
        Ok(())
    }
}
impl Write for Console {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.unicode {
            self.pending.extend_from_slice(bytes);
            // Un bloque del pipe puede cortar un carácter UTF-8; se completa en el siguiente.
            let count = match std::str::from_utf8(&self.pending) {
                Err(error) if error.error_len().is_none() => error.valid_up_to(),
                _ => self.pending.len(),
            };
            self.emit(count)?;
            return Ok(bytes.len());
        }
        let mut written = 0;
        if unsafe {
            WriteFile(
                self.handle as Handle,
                bytes.as_ptr(),
                bytes.len().min(u32::MAX as usize) as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        } == 0
        {
            Err(io::Error::last_os_error())
        } else {
            Ok(written as usize)
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        self.emit(self.pending.len())
    }
}

struct Redirect {
    saved: [Handle; 2],
    writes: Option<[OwnedHandle; 2]>,
    stop: mpsc::Sender<()>,
    done: mpsc::Receiver<io::Result<()>>,
}

impl Redirect {
    fn start(file: File) -> io::Result<Self> {
        let _ = io::stdout().flush();
        let _ = io::stderr().flush();
        let (out_read, out_write) = pipe()?;
        let (err_read, err_write) = pipe()?;
        let saved = unsafe { [GetStdHandle(STDOUT), GetStdHandle(STDERR)] };
        let console = [saved[0] as usize, saved[1] as usize];
        let (stop, stopping) = mpsc::channel();
        let (completed, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("vmaxpanel-log".into())
            .spawn(move || {
                let result = pump(file, [out_read, err_read], console, stopping);
                let _ = completed.send(result);
            })?;
        let mut redirect = Self {
            saved,
            writes: Some([out_write, err_write]),
            stop,
            done,
        };
        let writes = redirect.writes.as_ref().unwrap();
        if unsafe { SetStdHandle(STDOUT, writes[0].0) } == 0
            || unsafe { SetStdHandle(STDERR, writes[1].0) } == 0
        {
            let error = io::Error::last_os_error();
            let _ = redirect.finish();
            return Err(error);
        }
        Ok(redirect)
    }

    fn finish(&mut self) -> io::Result<()> {
        if self.writes.is_none() {
            return Ok(());
        }
        let _ = io::stdout().flush();
        let _ = io::stderr().flush();
        unsafe {
            SetStdHandle(STDOUT, self.saved[0]);
            SetStdHandle(STDERR, self.saved[1]);
        }
        self.writes.take();
        let _ = self.stop.send(());
        self.done
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "el log no cerró en 2 s"))?
    }
}
impl Drop for Redirect {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

fn pump(
    mut file: File,
    reads: [OwnedHandle; 2],
    consoles: [usize; 2],
    stop: mpsc::Receiver<()>,
) -> io::Result<()> {
    let mut stopping = false;
    let mut failure = None;
    let mut consoles = consoles.map(Console::new);
    loop {
        let mut activity = false;
        for (read, console) in reads.iter().zip(consoles.iter_mut()) {
            let mut available = 0;
            let ok = unsafe {
                PeekNamedPipe(
                    read.0,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut available,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || available == 0 {
                continue;
            }
            let mut buffer = [0u8; 4096];
            let mut count = 0;
            if unsafe {
                ReadFile(
                    read.0,
                    buffer.as_mut_ptr(),
                    available.min(buffer.len() as u32),
                    &mut count,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                continue;
            }
            activity = true;
            if let Err(error) =
                Tee::new(&mut file, Some(console)).write_all(&buffer[..count as usize])
            {
                failure = Some(error);
            }
        }
        if stopping && !activity {
            break;
        }
        if !stopping {
            match stop.recv_timeout(Duration::from_millis(1)) {
                Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => stopping = true,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
    for console in &mut consoles {
        let _ = console.flush();
    }
    if let Some(error) = failure {
        Err(error)
    } else {
        file.flush()
    }
}
