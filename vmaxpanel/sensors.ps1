# Sidecar de sensores para VMax Panel.
# Emite una linea JSON por segundo a stdout, con ids canonicos de metrica ya
# namespaceados por provider, mas un bloque "caps" con lo que funciono aca.
#
#   gsa1    Gigabyte GSA1 ACPI-WMI (driverless): temp CPU (id2), temp VRM (id4), VCore (EZV id5)
#   pdh     % Processor Performance x base clock -> clock real de CPU
#   lhm     LibreHardwareMonitor: GPU (los discos van por la API de almacenamiento de Windows, sin USB)
#   cpulhm  LibreHardwareMonitor CPU: package power y por-nucleo (temp/clock/carga)
#   mobo    SuperIO de la placa: fans y temperaturas
#   smbios  Win32_PhysicalMemory: velocidad real de la RAM (estaba horneada en el perfil)
#
# SOLO lecturas. GSA1 tambien expone PIOWrite/MEMWrite/PCIWrite (escritura
# arbitraria a puertos, memoria fisica y espacio PCI): no se invocan.
#
# "caps" se recalcula en CADA vuelta del loop, a partir de si esa vuelta trajo
# datos usables. No es un latch fijado al arrancar: si una fuente se cae en
# la mitad de la corrida deja de reportar caps=true (con motivo, del lado
# Python), y si vuelve, se recupera sola. Solo el setup caro (abrir el objeto
# CIM de GSA1, cargar LibreHardwareMonitor y abrir Computer) se hace una sola
# vez arriba; lo que se re-evalua siempre es si LA LECTURA de esta vuelta dio
# un valor utilizable.
$ErrorActionPreference = 'SilentlyContinue'

# --- GSA1 (solo Gigabyte): setup una sola vez ---
$gsa = Get-CimInstance -Namespace root\WMI -ClassName GSA1_ACPIMethod

# --- base clock real de ESTA CPU (antes estaba quemado en 2500) ---
$baseMhz = (Get-CimInstance Win32_Processor | Select-Object -First 1).MaxClockSpeed
if (-not $baseMhz -or $baseMhz -le 0) { $baseMhz = 0 }
$cpuName = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name

# --- % Processor Performance sin depender del idioma de Windows ---
# Get-Counter solo acepta nombres localizados: en un Windows en espanol
# '\Processor Information(...)' no existe, Get-Counter devuelve $null y el
# indexado de abajo mataba el script entero (GPU, temps y discos en blanco).
# Traducir por las tablas de Perflib no alcanza: este contador es de un
# proveedor v2 y no figura en 'Counter 00A'. PdhAddEnglishCounter es la API
# hecha para esto. Lee igual que Get-Counter -MaxSamples 1: dos muestras a 1 s
# y sin tope en 100 (este contador pasa de 100 con turbo).
$pdhPerf = $null
try {
    Add-Type -ErrorAction Stop -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class PdhIngles {
    [StructLayout(LayoutKind.Explicit)]
    struct Valor { [FieldOffset(0)] public uint Estado; [FieldOffset(8)] public double Doble; }
    [DllImport("pdh.dll", CharSet = CharSet.Unicode)]
    static extern uint PdhOpenQueryW(string fuente, IntPtr usuario, out IntPtr consulta);
    [DllImport("pdh.dll", CharSet = CharSet.Unicode)]
    static extern uint PdhAddEnglishCounterW(IntPtr consulta, string ruta, IntPtr usuario, out IntPtr contador);
    [DllImport("pdh.dll")]
    static extern uint PdhCollectQueryData(IntPtr consulta);
    [DllImport("pdh.dll")]
    static extern uint PdhGetFormattedCounterValue(IntPtr contador, uint formato, IntPtr tipo, out Valor valor);
    const uint PDH_FMT_DOUBLE = 0x200, PDH_FMT_NOCAP100 = 0x8000;
    public static object Abrir(string ruta) {
        IntPtr q, c;
        if (PdhOpenQueryW(null, IntPtr.Zero, out q) != 0) return null;
        if (PdhAddEnglishCounterW(q, ruta, IntPtr.Zero, out c) != 0) return null;
        return new IntPtr[] { q, c };
    }
    public static double? Leer(object h) {
        IntPtr[] p = (IntPtr[])h;
        if (PdhCollectQueryData(p[0]) != 0) return null;
        System.Threading.Thread.Sleep(1000);
        if (PdhCollectQueryData(p[0]) != 0) return null;
        Valor v;
        if (PdhGetFormattedCounterValue(p[1], PDH_FMT_DOUBLE | PDH_FMT_NOCAP100, IntPtr.Zero, out v) != 0) return null;
        return v.Doble;
    }
}
'@
    $pdhPerf = [PdhIngles]::Abrir('\Processor Information(_Total)\% Processor Performance')
} catch { $pdhPerf = $null }

# --- velocidad de la RAM: una sola vez, SMBIOS no cambia mientras Windows corre ---
# ConfiguredClockSpeed es la velocidad a la que esta corriendo; Speed es la del
# SPD. Se prefiere la configurada y se cae a la otra si la placa no la reporta.
# El modelo de la placa: una sola vez, tampoco cambia. Estaba horneado como
# etiqueta en el perfil Apex, asi que en cualquier otra maquina el panel mostraba
# con total seguridad una placa que no era la instalada.
$boardName = (Get-CimInstance Win32_BaseBoard | Select-Object -First 1).Product
if ($boardName) { $boardName = "$boardName".Trim().ToUpper() } else { $boardName = "" }

$mem = Get-CimInstance Win32_PhysicalMemory | Select-Object -First 1
$memSpeed = $mem.ConfiguredClockSpeed
if (-not $memSpeed -or $memSpeed -le 0) { $memSpeed = $mem.Speed }
if (-not $memSpeed -or $memSpeed -le 0) { $memSpeed = 0 }

# --- VRAM total por adaptador: una sola vez, no cambia ---
# Hace falta porque en AMD LibreHardwareMonitor NO expone el total, solo cuanta
# VRAM hay usada (SmallData 'D3D Dedicated Memory Used', en MB). Sin el total no
# hay porcentaje.
# La fuente NO es Win32_VideoController.AdapterRAM: ese campo es un uint32 y se
# desborda arriba de 4 GB, asi que en una placa de 16 GB miente. qwMemorySize es
# de 64 bits y lo escribe el propio driver.
$vramTotalMB = @{}
$claseDisplay = 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}'
foreach ($k in (Get-ChildItem $claseDisplay)) {
    $p = Get-ItemProperty $k.PSPath
    $q = $p.'HardwareInformation.qwMemorySize'
    if ($q -and $p.DriverDesc) { $vramTotalMB[[string]$p.DriverDesc] = [math]::Round($q / 1MB) }
}

# --- LHM: setup una sola vez ---
$comp = $null
try {
    Add-Type -Path "$PSScriptRoot\lib\LibreHardwareMonitorLib.dll" -ErrorAction Stop
    $comp = New-Object LibreHardwareMonitor.Hardware.Computer
    $comp.IsGpuEnabled = $true
    # Discos APAGADOS en LHM. Open() le manda SMART por passthrough a CADA disco,
    # pendrives incluidos -- su filtro de "removible" no los agarra porque muchos
    # se declaran disco fijo. Un pendrive USB 2.0 genérico (2026-11-03) se colgó
    # con ese pedido: Open() no volvía nunca y el sidecar entero, CPU y GPU
    # incluidas, dejó de mandar datos mientras estuvo enchufado. Las temperaturas
    # de disco salen de Windows más abajo (Leer-Discos), excluyendo USB/SD.
    $comp.IsStorageEnabled = $false
    # CPU y placa habilitados: de aca salen package power, las temperaturas por
    # nucleo, los RPM de los fans y las temperaturas de placa.
    #
    # ESTADO ACTUAL: con LibreHardwareMonitor 0.9.5 o mas nuevo esto no carga ningun
    # driver de la lista de bloqueo. El acceso a MSR y a los puertos LPC va por
    # PawnIO, cuyos modulos viajan embebidos en el ensamblado; PawnIO tiene que estar
    # instalado en el sistema. `--diagnose` informa cual usa el DLL que haya puesto.
    #
    # HISTORIA, porque explica dos verificaciones que dieron falsos OK y conviene no
    # repetirlas. Hasta 0.9.3 esto cargaba WinRing0 -- lista de drivers vulnerables
    # de Windows, lectura y escritura arbitraria de kernel, certificado vencido en
    # 2008 -- y el proyecto documentaba lo contrario:
    #
    #   1. Se verifico buscando un servicio llamado "WinRing0" y no aparecio. Pero
    #      WinRing0 nombra su servicio segun el proceso ANFITRION: desde este sidecar
    #      quedaba como `R0powershell`, escrito como `powershell.sys` al lado de
    #      powershell.exe.
    #   2. Se intento evitarlo apagando IsCpuEnabled. No sirve: medido en Windows
    #      PowerShell 5.1 contra el DLL 0.9.3, con TODOS los subsistemas apagados --
    #      antes False / tras Open() True / tras Close() False. Open() lo cargaba
    #      igual, asi que apagar subsistemas solo costaba metricas.
    #
    # La leccion que queda: mirar un solo lugar y creerle al resultado negativo es el
    # modo de falla de este proyecto, porque produce evidencia positiva de que todo
    # esta bien. Comprobar con:
    #     Get-CimInstance Win32_SystemDriver | Where-Object { $_.Name -match '^R0' }
    #
    # Lo que ese experimento SI da es la mitigacion: Close() lo descarga. El driver
    # quedaba residente para siempre solo porque nunca cerrabamos.
    $comp.IsCpuEnabled = $true
    $comp.IsMotherboardEnabled = $true
    $comp.Open()
} catch { $comp = $null }

# Cerrar el objeto quita el servicio del driver; no cerrarlo lo deja cargado
# despues de que el panel se baja. Solo cubre las salidas ordenadas: sidecar.py
# mata con terminate(), que en Windows no corre nada de esto. Por eso `--diagnose`
# ademas REPORTA el servicio que haya quedado vivo, en vez de confiar en esto.
function Cerrar-LHM {
    if ($null -ne $script:comp) {
        try { $script:comp.Close() } catch { }
        $script:comp = $null
    }
}
trap { Cerrar-LHM; break }
Register-EngineEvent PowerShell.Exiting -Action { Cerrar-LHM } | Out-Null

# Apagado ordenado. Sin esto el padre mata con TerminateProcess, que en Windows no
# corre trap ni handlers, y el servicio del driver queda cargado despues de bajar el
# panel. El padre señaliza este evento y espera; matar sigue siendo el respaldo.
$evento = $null
if ($env:VMAXPANEL_STOP_EVENT) {
    try {
        $evento = New-Object System.Threading.EventWaitHandle(
            $false, [System.Threading.EventResetMode]::ManualReset,
            $env:VMAXPANEL_STOP_EVENT)
    } catch { $evento = $null }
}

function Gsa-Temp([byte]$id) {
    (Invoke-CimMethod -InputObject $gsa -MethodName ZFCGetCurrentTemp -Arguments @{ id = $id }).value
}

function Sensor($hw, $type, $name) {
    ($hw.Sensors | Where-Object { $_.SensorType -eq $type -and $_.Name -eq $name } |
        Select-Object -First 1).Value
}

# --- Temperaturas de disco por Windows, nunca a un disco USB ---
# Fuente: MSFT_PhysicalDisk + su MSFT_StorageReliabilityCounter (la API de
# almacenamiento de Windows, ~50 ms por disco). Se filtra por BusType ANTES de
# pedir nada: 7 USB, 12 SD, 13 MMC, 14 Virtual, 15 FileBackedVirtual. Cada
# consulta lleva tope de tiempo: un disco que no contesta deja su columna en
# null, no frena el loop (el panel tiene watchdog de ~2-3 s, ver CLAUDE.md).
#
# Los NOMBRES salen de las letras de unidad. MSFT_Partition NO sirve para eso:
# enumera todos los discos por dentro y, con el pendrive trabado, se colgó más
# de un minuto aun filtrando por DiskNumber. En cambio IOCTL_STORAGE_GET_DEVICE_NUMBER
# sobre \\.\X: con acceso 0 lo contesta el administrador de volúmenes sin I/O al
# dispositivo. Letras de unidades extraíbles ni se abren.
#
# Por qué el nombre y no "SSD 1": el orden de enumeración no es el de Windows y
# el perfil se comparte; un rótulo escrito a mano miente en otra máquina (el
# mismo modo de falla que la RAM horneada en 6000). Varias letras en un disco
# se juntan ("C:/D:"); sin letra, el número de disco de Windows ("#2").
try {
    Add-Type -ErrorAction Stop -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class DiscoDeLetra {
    [StructLayout(LayoutKind.Sequential)]
    struct NumeroDispositivo { public uint Tipo; public int Disco; public int Particion; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr CreateFileW(string n, uint acceso, uint compartir, IntPtr sa, uint disp, uint flags, IntPtr t);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool DeviceIoControl(IntPtr h, uint codigo, IntPtr entrada, uint largoEntrada,
        out NumeroDispositivo salida, uint largoSalida, out uint devuelto, IntPtr ov);
    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr h);
    const uint IOCTL_STORAGE_GET_DEVICE_NUMBER = 0x2D1080;
    // -1 si no se pudo: la letra no es de un disco o no se abrio.
    public static int Numero(char letra) {
        IntPtr h = CreateFileW(@"\\.\" + letra + ":", 0, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
        if (h == new IntPtr(-1)) return -1;
        try {
            NumeroDispositivo n; uint r;
            if (!DeviceIoControl(h, IOCTL_STORAGE_GET_DEVICE_NUMBER, IntPtr.Zero, 0, out n,
                    (uint)Marshal.SizeOf(typeof(NumeroDispositivo)), out r, IntPtr.Zero)) return -1;
            return n.Disco;
        } finally { CloseHandle(h); }
    }
}
'@
} catch { }

$nsAlmacen = 'root\Microsoft\Windows\Storage'
$busSinPreguntar = @(7, 12, 13, 14, 15)
$discosFisicos = @()
$letrasPorDisco = @{}
$discosLeidos = [datetime]::MinValue
$discosRes = @()

function Leer-Discos {
    # La lista de discos, sus letras y sus temperaturas se refrescan cada 30 s.
    if (([datetime]::Now - $script:discosLeidos).TotalSeconds -ge 30) {
        $script:discosLeidos = [datetime]::Now
        $script:discosFisicos = @(Get-CimInstance -Namespace $nsAlmacen -ClassName MSFT_PhysicalDisk `
                -OperationTimeoutSec 2 | Where-Object { $busSinPreguntar -notcontains [int]$_.BusType })
        $mapa = @{}
        # GetDriveType no toca el dispositivo; IsReady y compania si, no se usan.
        foreach ($u in [System.IO.DriveInfo]::GetDrives()) {
            if ($u.DriveType -ne [System.IO.DriveType]::Fixed) { continue }
            $letra = $u.Name[0]
            $n = -1
            try { $n = [DiscoDeLetra]::Numero($letra) } catch { }
            if ($n -lt 0) { continue }
            if (-not $mapa.ContainsKey("$n")) { $mapa["$n"] = @() }
            $mapa["$n"] += "${letra}:"
        }
        $script:letrasPorDisco = $mapa
        # Las temperaturas tambien se leen cada 30 s, no en cada vuelta. Cada
        # MSFT_StorageReliabilityCounter le cuesta CPU a WmiPrvSE y a smphost, y
        # un disco no cambia de temperatura en un segundo. Entre lecturas se
        # reemite el ultimo valor, asi el gate de frescura sigue viendo datos.
        $res = @()
        foreach ($d in $script:discosFisicos) {
            $t = $null
            try {
                $r = Get-CimAssociatedInstance -InputObject $d -ResultClassName MSFT_StorageReliabilityCounter `
                        -OperationTimeoutSec 2
                if ($null -ne $r.Temperature -and $r.Temperature -gt 0) { $t = [double]$r.Temperature }
            } catch { }
            $letras = $script:letrasPorDisco["$($d.DeviceId)"]
            $nombre = if ($letras) { ($letras | Sort-Object) -join '/' } else { "#$($d.DeviceId)" }
            $res += ,@{ temp = $t; name = $nombre }
        }
        $script:discosRes = $res
    }
    , $script:discosRes
}

while ($true) {
    $out = [ordered]@{}
    $caps = [ordered]@{ gsa1 = $false; pdh = $false; lhm = $false; smbios = $false;
                        cpulhm = $false; mobo = $false }

    # El unico cap que no se re-evalua contra una lectura nueva: SMBIOS se leyo
    # arriba y no cambia hasta el proximo arranque. Se emite igual en cada
    # vuelta para que el gate de frescura del lado Python lo cubra como al
    # resto -- si el sidecar muere, el valor deja de servirse en vez de quedar
    # congelado en pantalla.
    if ($memSpeed -gt 0 -or $boardName) {
        $caps.smbios = $true
        $sm = [ordered]@{}
        if ($memSpeed -gt 0) { $sm.'mem.speed' = [int]$memSpeed }
        if ($boardName)      { $sm.'mb.name'   = $boardName }
        $out.smbios = $sm
    }

    if ($gsa) {
        $g = [ordered]@{}
        $g.'cpu.temp'     = Gsa-Temp 2
        $g.'cpu.vrm_temp' = Gsa-Temp 4
        $v = (Invoke-CimMethod -InputObject $gsa -MethodName EZVGetVoltage -Arguments @{ Id = 5 }).Value
        $g.'cpu.vcore'    = if ($null -ne $v -and $v -gt 0) { [math]::Round($v / 1000.0, 3) } else { $null }
        # caps.gsa1 refleja ESTA lectura: 0 es un valor real para algunos
        # sensores, asi que se prueba contra $null, no contra falsy.
        if ($null -ne $g.'cpu.temp' -or $null -ne $g.'cpu.vrm_temp' -or $null -ne $g.'cpu.vcore') {
            $caps.gsa1 = $true
        }
        $out.gsa1 = $g
    }

    if ($baseMhz -gt 0) {
        $perf = $null
        if ($null -ne $pdhPerf) { $perf = [PdhIngles]::Leer($pdhPerf) }
        if ($null -ne $perf) {
            $caps.pdh = $true
            $out.pdh = [ordered]@{ 'cpu.clock' = [int]($baseMhz * $perf / 100.0); 'cpu.name' = $cpuName }
        }
    }

    if ($comp) {
        $l = [ordered]@{}
        $cpuh = [ordered]@{}
        $mobo = [ordered]@{}
        $discos = @()
        $lhmOk = $false
        foreach ($hw in $comp.Hardware) {
            $hw.Update()
            switch -Wildcard ("$($hw.HardwareType)") {
                'Cpu' {
                    # Package power: el dato que estaba dado por imposible.
                    $cpuh.'cpu.power' = Sensor $hw 'Power' 'CPU Package'
                    # Temperatura del paquete. Sin esto cpu.temp lo servia SOLO la
                    # via GSA1 de Gigabyte, asi que en cualquier otra placa el
                    # numero principal del panel quedaba vacio aunque LHM anduviera.
                    # Intel la llama 'CPU Package'; AMD 'Core (Tctl/Tdie)'.
                    # La prioridad de providers ya pone gsa1 antes que cpulhm, asi
                    # que en una Gigabyte sigue mandando el sensor de la placa.
                    $t = Sensor $hw 'Temperature' 'CPU Package'
                    if ($null -eq $t) { $t = Sensor $hw 'Temperature' 'Core (Tctl/Tdie)' }
                    if ($null -eq $t) { $t = Sensor $hw 'Temperature' 'CPU Cores' }
                    if ($null -ne $t) { $cpuh.'cpu.temp' = [math]::Round($t, 1) }
                    # Por nucleo, con la numeracion 1-based de LHM para que
                    # coincida con lo que muestran las otras herramientas.
                    foreach ($s in $hw.Sensors) {
                        $n = $null
                        if ($s.Name -match '^CPU Core #(\d+)$') { $n = $Matches[1] }
                        if ($null -eq $n -or $null -eq $s.Value) { continue }
                        switch ("$($s.SensorType)") {
                            'Temperature' { $cpuh."core.$n.temp"  = [math]::Round($s.Value, 1) }
                            'Clock'       { $cpuh."core.$n.clock" = [math]::Round($s.Value) }
                        }
                    }
                    # La carga viene por THREAD ("CPU Core #3 Thread #2"): la
                    # del nucleo es el promedio de sus threads, que es lo que
                    # significa "cuanto se esta usando ese nucleo".
                    $porNucleo = @{}
                    foreach ($s in $hw.Sensors) {
                        if ("$($s.SensorType)" -ne 'Load') { continue }
                        if ($s.Name -notmatch '^CPU Core #(\d+) Thread #\d+$') { continue }
                        if ($null -eq $s.Value) { continue }
                        $k = $Matches[1]
                        if (-not $porNucleo.ContainsKey($k)) { $porNucleo[$k] = @() }
                        $porNucleo[$k] += [double]$s.Value
                    }
                    foreach ($k in $porNucleo.Keys) {
                        $cpuh."core.$k.load" = [math]::Round(($porNucleo[$k] | Measure-Object -Average).Average, 1)
                    }
                }
                'Gpu*' {
                    $l.'gpu.name'    = $hw.Name
                    $l.'gpu.load'    = Sensor $hw 'Load' 'GPU Core'
                    # 'Load' 'GPU Memory' NO es la VRAM ocupada: en AMD es la
                    # carga del BUS de memoria. Daba 1% con 1,5 GB de 16 GB en
                    # uso, o sea un 9% real, y la metrica se llama "VRAM usada".
                    # NVIDIA e Intel sirven usado y total directo; AMD solo el
                    # usado, y el total sale del registro (ver $vramTotalMB).
                    $vramUsadaMB = Sensor $hw 'SmallData' 'GPU Memory Used'
                    $vramTotal   = Sensor $hw 'SmallData' 'GPU Memory Total'
                    if ($null -eq $vramUsadaMB) {
                        $vramUsadaMB = Sensor $hw 'SmallData' 'D3D Dedicated Memory Used'
                    }
                    if ($null -eq $vramTotal) { $vramTotal = $vramTotalMB[[string]$hw.Name] }
                    # Sin total no se publica nada: la metrica queda no
                    # disponible y el panel lo dice, que es mejor que un numero
                    # inventado con un total adivinado.
                    if ($null -ne $vramUsadaMB -and $vramTotal -gt 0) {
                        $l.'gpu.vram' = [math]::Round(100 * $vramUsadaMB / $vramTotal, 1)
                        $l.'gpu.vram_used'  = [math]::Round($vramUsadaMB / 1024.0, 1)
                        $l.'gpu.vram_total' = [math]::Round($vramTotal / 1024.0, 1)
                    }
                    $l.'gpu.temp'    = Sensor $hw 'Temperature' 'GPU Core'
                    $l.'gpu.hotspot' = Sensor $hw 'Temperature' 'GPU Hot Spot'
                    $l.'gpu.power'   = Sensor $hw 'Power' 'GPU Package'
                    $l.'gpu.clock'   = Sensor $hw 'Clock' 'GPU Core'
                    $l.'gpu.fan'     = Sensor $hw 'Fan' 'GPU Fan'
                    if ($null -ne $l.'gpu.load' -or $null -ne $l.'gpu.temp') { $lhmOk = $true }
                }
                'Motherboard' {
                    # Los sensores de la placa viven en el SuperIO, que cuelga
                    # como SubHardware: el Motherboard en si reporta 0.
                    $tmp = 0
                    foreach ($sub in $hw.SubHardware) {
                        $sub.Update()
                        foreach ($s in $sub.Sensors) {
                            if ($null -eq $s.Value) { continue }
                            switch ("$($s.SensorType)") {
                                'Fan' {
                                    if ($s.Name -match '#(\d+)$') {
                                        $mobo."fan.$($Matches[1]).rpm" = [math]::Round($s.Value)
                                    }
                                }
                                'Temperature' {
                                    $mobo."mb.temp.$tmp" = [math]::Round($s.Value, 1)
                                    # El NOMBRE viaja junto al valor. En las placas
                                    # que LibreHardwareMonitor conoce -- 332 modelos,
                                    # ver SuperIOHardware.GetBoardSpecificConfiguration
                                    # -- esto ya viene como "VRM" o "Chipset", y hasta
                                    # ahora se descartaba: el panel sabia el numero de
                                    # entrada del chip y no que era. En el resto llega
                                    # como "Temperature #N" y el lado Python lo puede
                                    # completar si conoce el modelo de placa.
                                    $mobo."mb.temp.name.$tmp" = "$($s.Name)"
                                    $tmp++
                                }
                            }
                        }
                    }
                    # CPU_FAN es el primer conector en las placas Gigabyte, y en
                    # esta maquina es el unico que gira con el equipo encendido
                    # (los otros tres dan 0, sin nada conectado). Se expone
                    # ademas como cpu.fan; los fan.N.rpm quedan disponibles por
                    # si en otra placa el orden es distinto.
                    if ($mobo.Contains('fan.1.rpm')) { $mobo.'cpu.fan' = $mobo.'fan.1.rpm' }
                }
            }
        }
        # Los discos se numeran ORDENADOS POR NOMBRE, no por la enumeracion de
        # LibreHardwareMonitor, que no sigue ningun orden util: aca devuelve D:,
        # C:, E: y el panel mostraba las tres columnas desordenadas. Ordenar aca
        # y no en el perfil es lo que hace que el perfil siga sirviendo en otra
        # maquina: si el orden lo arreglara el perfil (columna 0 -> disk.temp.1)
        # seria otro valor horneado, y en cualquier otro equipo saldria mezclado.
        #
        # El indice sigue sin depender de cuantos discos CONTESTARON: las dos
        # claves se emiten siempre para cada disco, con temp null si esta vuelta
        # no hubo lectura. Antes el contador subia solo cuando habia temperatura,
        # asi que un SSD que falla una vuelta CORRIA el indice de todos los que
        # venian despues y los tres numeros del panel cambiaban de significado
        # entre muestras sin que nada avisara -- y LhmProvider.served descubre los
        # ids de la PRIMERA muestra, asi que un disco ausente ahi no volvia a
        # aparecer nunca.
        #
        # Lo que si puede correr el indice es que cambien las letras (se monta un
        # pendrive en D:). Eso ya no puede mentir: el nombre viaja en la MISMA
        # muestra que la temperatura, asi que la columna se reetiqueta sola. Era
        # justamente el rotulo escrito a mano lo que hacia silencioso el corrimiento.
        $discos = Leer-Discos
        foreach ($d in $discos) { if ($null -ne $d.temp) { $lhmOk = $true } }
        $i = 0
        foreach ($d in ($discos | Sort-Object { $_.name })) {
            $l."disk.temp.$i" = $d.temp
            $l."disk.name.$i" = $d.name
            $i++
        }
        # caps.lhm refleja si ESTA vuelta realmente saco algun sensor de GPU o
        # disco, no si Computer.Open() funciono al arrancar.
        $caps.lhm = $lhmOk
        $out.lhm = $l
        # Cada namespace nuevo reporta su propia capacidad: que la GPU responda
        # no dice nada sobre si el SuperIO de la placa esta accesible.
        if ($cpuh.Count -gt 0) { $caps.cpulhm = $true; $out.cpulhm = $cpuh }
        if ($mobo.Count -gt 0) { $caps.mobo = $true;   $out.mobo = $mobo }
    }

    $out.caps = $caps
    ($out | ConvertTo-Json -Compress -Depth 4)
    [Console]::Out.Flush()
    Start-Sleep -Milliseconds 900
    if ($null -ne $evento -and $evento.WaitOne(0)) { break }
}
Cerrar-LHM
