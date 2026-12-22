#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capability_inventory;
mod cleanup_engine;
mod cleanup_findings;
mod cleanup_progress;
mod complete_diagnostic;
mod cpu_diagnostic;
mod diagnostics;
mod diagnostics_store;
mod gpu_diagnostic;
mod memory_inventory;
mod memory_test;
mod network_diagnostic;
mod operation_contracts;
mod registry_executor;
mod safety;
mod service_manager;
mod service_profiles;
mod storage_diagnostic;
mod storage_integrity;
mod storage_integrity_executor;
mod system_compat;
mod task_registry;
mod technical_inventory;
mod technical_inventory_collectors;
mod technical_inventory_storage;
mod tweak_profiles;
mod windows_update;

use serde::Serialize;
use std::fs::OpenOptions;
use std::io::Write;
use std::io::{BufRead, BufReader, Read};
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Runtime};

use safety::{ChangeRecord, SafetyManager};
use service_profiles::ServiceProfileBackend;
use task_registry::{Task, TaskRegistry};

#[derive(Clone, Serialize, Debug)]
struct TaskResult {
    ok: bool,
    output: String,
    task_id: String,
    execution_id: String,
    risk: String,
    restore_point_created: bool,
    change_id: Option<String>,
}

type EventPayload = operation_contracts::CleanupEventEnvelope;

static BROWSER_CLEANUP_ENABLED: AtomicBool = AtomicBool::new(true);
static SHUTDOWN_ON_COMPLETE: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "windows")]
static STORAGE_SCRIPT_COUNTER: AtomicU64 = AtomicU64::new(0);

static SAFETY_STATE: std::sync::OnceLock<Arc<Mutex<SafetyManager>>> = std::sync::OnceLock::new();

static OPERATION_START_GATE: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();

fn operation_start_gate() -> &'static Mutex<()> {
    OPERATION_START_GATE.get_or_init(|| Mutex::new(()))
}

type SharedCleanupLifecycle = Arc<Mutex<operation_contracts::CleanupExecutionLifecycle>>;

#[derive(Clone, Debug)]
struct PreparedCleanup {
    task_id: String,
    created_at: Instant,
    reset_base_required: bool,
    restore_point_required: bool,
    restore_point: Option<Result<String, String>>,
}

#[derive(Clone, Debug)]
struct PreparedCleanupExecution {
    reset_base_required: bool,
    restore_point: Option<String>,
    restore_point_error: Option<String>,
    restore_point_required: bool,
}

#[derive(Clone, Serialize)]
struct CleanupPreparation {
    token: String,
    reset_base_required: bool,
    restore_point_required: bool,
    restore_point_created: bool,
    restore_point_error: Option<String>,
}

static PREPARED_CLEANUPS: std::sync::OnceLock<
    Mutex<std::collections::HashMap<String, PreparedCleanup>>,
> = std::sync::OnceLock::new();
static PREPARATION_COUNTER: AtomicU64 = AtomicU64::new(0);
const PREPARATION_TOKEN_TTL: Duration = Duration::from_secs(15 * 60);
const MAX_PREPARED_CLEANUPS: usize = 32;

fn prepared_cleanups() -> &'static Mutex<std::collections::HashMap<String, PreparedCleanup>> {
    PREPARED_CLEANUPS.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

fn requires_cleanup_preparation(task: &Task) -> bool {
    task.module != task_registry::TaskModule::Diagnostic
}

fn resolve_prepared_cleanup(
    task_id: &str,
    prepared: PreparedCleanup,
    proceed_without_restore_point: bool,
) -> Result<PreparedCleanupExecution, String> {
    if prepared.task_id != task_id {
        return Err("A preparação recebida pertence a outra tarefa.".to_string());
    }

    let (restore_point, restore_point_error) = match prepared.restore_point {
        Some(Ok(point)) => (Some(point), None),
        Some(Err(error)) if proceed_without_restore_point => (None, Some(error)),
        Some(Err(error)) => {
            return Err(format!(
                "A tarefa não pode começar sem autorização para prosseguir sem ponto de restauração: {error}"
            ));
        }
        None => (None, None),
    };

    Ok(PreparedCleanupExecution {
        reset_base_required: prepared.reset_base_required,
        restore_point,
        restore_point_error,
        restore_point_required: prepared.restore_point_required,
    })
}

fn take_prepared_cleanup(
    token: &str,
    task_id: &str,
    proceed_without_restore_point: bool,
) -> Result<PreparedCleanupExecution, String> {
    let mut preparations = prepared_cleanups().lock().unwrap();
    preparations.retain(|_, prepared| prepared.created_at.elapsed() < PREPARATION_TOKEN_TTL);
    let prepared = preparations
        .remove(token)
        .ok_or_else(|| "A preparação expirou, foi cancelada ou já foi utilizada.".to_string())?;
    resolve_prepared_cleanup(task_id, prepared, proceed_without_restore_point)
}

fn transition_cleanup_lifecycle(
    lifecycle: &Option<SharedCleanupLifecycle>,
    next: operation_contracts::CleanupExecutionState,
) -> Result<(), String> {
    match lifecycle {
        Some(lifecycle) => lifecycle.lock().unwrap().transition(next),
        None => Ok(()),
    }
}

fn record_cleanup_progress(
    lifecycle: &Option<SharedCleanupLifecycle>,
    progress: operation_contracts::CleanupProgress,
) -> Result<(), String> {
    match lifecycle {
        Some(lifecycle) => lifecycle.lock().unwrap().record_progress(progress),
        None => Ok(()),
    }
}

fn finish_cleanup_lifecycle(
    lifecycle: &Option<SharedCleanupLifecycle>,
    state: operation_contracts::CleanupExecutionState,
    message: impl Into<String>,
    change_id: Option<String>,
) -> Result<(), String> {
    match lifecycle {
        Some(lifecycle) => lifecycle
            .lock()
            .unwrap()
            .finish(state, message, change_id)
            .map(|_| ()),
        None => Ok(()),
    }
}

static RESTORE_POINT_RESPONSES: std::sync::OnceLock<
    Mutex<std::collections::HashMap<String, mpsc::Sender<bool>>>,
> = std::sync::OnceLock::new();

fn restore_point_responses() -> &'static Mutex<std::collections::HashMap<String, mpsc::Sender<bool>>>
{
    RESTORE_POINT_RESPONSES.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

fn safety_state() -> &'static Arc<Mutex<SafetyManager>> {
    SAFETY_STATE.get_or_init(|| Arc::new(Mutex::new(SafetyManager::new())))
}

fn emit_event<R: Runtime>(
    app: &AppHandle<R>,
    event: &str,
    task_id: &str,
    execution_id: &str,
    message: &str,
    ok: bool,
    progress: Option<&str>,
    risk: &str,
) {
    let payload = EventPayload {
        event: event.to_string(),
        task_id: task_id.to_string(),
        execution_id: execution_id.to_string(),
        message: message.to_string(),
        ok,
        progress: progress.map(str::to_string),
        risk: risk.to_string(),
    };

    let _ = app.emit("qboa-event", payload);
}

fn decode_process_output(bytes: &[u8]) -> String {
    // Algumas ferramentas do Windows escrevem UTF-16LE diretamente no pipe.
    // Esses bytes também podem ser aceitos como UTF-8 válido por conter NULs,
    // o que aparecia no registro como caracteres separados e acentos quebrados.
    let pairs = bytes.chunks_exact(2);
    let pair_count = pairs.len();
    if pair_count >= 4 {
        let mut little_endian_zeroes = 0usize;
        let mut big_endian_zeroes = 0usize;
        for pair in bytes.chunks_exact(2) {
            little_endian_zeroes += usize::from(pair[1] == 0);
            big_endian_zeroes += usize::from(pair[0] == 0);
        }
        if little_endian_zeroes * 4 >= pair_count * 3 && big_endian_zeroes * 4 <= pair_count {
            let wide = bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect::<Vec<_>>();
            return String::from_utf16_lossy(&wide);
        }
        if big_endian_zeroes * 4 >= pair_count * 3 && little_endian_zeroes * 4 <= pair_count {
            let wide = bytes
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect::<Vec<_>>();
            return String::from_utf16_lossy(&wide);
        }
    }

    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    #[cfg(target_os = "windows")]
    {
        // DISM e ferramentas antigas também podem emitir a página OEM do Windows.
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn MultiByteToWideChar(
                code_page: u32,
                flags: u32,
                input: *const i8,
                input_len: i32,
                output: *mut u16,
                output_len: i32,
            ) -> i32;
        }
        if !bytes.is_empty() && bytes.len() <= i32::MAX as usize {
            let required = unsafe {
                MultiByteToWideChar(
                    1,
                    0,
                    bytes.as_ptr().cast(),
                    bytes.len() as i32,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if required > 0 {
                let mut wide = vec![0u16; required as usize];
                let written = unsafe {
                    MultiByteToWideChar(
                        1,
                        0,
                        bytes.as_ptr().cast(),
                        bytes.len() as i32,
                        wide.as_mut_ptr(),
                        required,
                    )
                };
                if written > 0 {
                    return String::from_utf16_lossy(&wide[..written as usize]);
                }
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}
fn forward_output<R: Read + Send + 'static>(
    stream: R,
    sender: mpsc::Sender<String>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        // DISM atualiza a barra com carriage return (\\r), sem newline.
        // Lemos por blocos para emitir cada atualização como uma substituição da linha atual.
        let mut reader = BufReader::new(stream);
        let mut chunk = [0u8; 4096];
        let mut line = Vec::new();
        let mut previous_was_cr = false;
        let mut skip_utf16_newline_null = false;
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => {
                    if !line.is_empty() {
                        let text = decode_process_output(&line);
                        let _ = sender.send(text);
                    }
                    break;
                }
                Ok(count) => {
                    for byte in &chunk[..count] {
                        if skip_utf16_newline_null {
                            skip_utf16_newline_null = false;
                            if *byte == 0 {
                                continue;
                            }
                        }
                        if previous_was_cr && *byte == 0 {
                            // O NUL seguinte ao CR faz parte do terminador UTF-16LE.
                            continue;
                        }
                        if *byte == b'\r' || *byte == b'\n' {
                            if *byte == b'\n' && previous_was_cr {
                                previous_was_cr = false;
                                skip_utf16_newline_null = true;
                                continue;
                            }
                            let text = decode_process_output(&line);
                            line.clear();
                            if sender.send(text).is_err() {
                                return;
                            }
                            previous_was_cr = *byte == b'\r';
                        } else {
                            line.push(*byte);
                            previous_was_cr = false;
                        }
                    }
                }
                Err(error) => {
                    let _ = sender.send(format!("Falha ao ler saída do processo: {error}"));
                    break;
                }
            }
        }
    })
}
fn configure_hidden_console(command: &mut Command) {
    #[cfg(target_os = "windows")]
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    #[cfg(not(target_os = "windows"))]
    let _ = command;
}

fn execution_log_path() -> std::path::PathBuf {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Qboa Digital")
        .join("logs");
    let _ = std::fs::create_dir_all(&root);
    root.join("execution.log")
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct LocalSystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[cfg(target_os = "windows")]
fn local_timestamp() -> String {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(time: *mut LocalSystemTime);
    }
    let mut now = LocalSystemTime {
        year: 0,
        month: 0,
        day_of_week: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    unsafe {
        GetLocalTime(&mut now);
    }
    format!(
        "{:02}:{:02} {:02}-{:02}-{:04}",
        now.hour, now.minute, now.day, now.month, now.year
    )
}

#[cfg(not(target_os = "windows"))]
fn local_timestamp() -> String {
    "hora local indisponível".to_string()
}

fn humanize_execution_log(message: &str) -> String {
    let (key, details) = message.split_once(' ').unwrap_or((message, ""));
    let label = match key {
        "task-started" => "Tarefa iniciada",
        "snapshot-started" => "Captura de segurança iniciada",
        "snapshot-failed" => "Falha na captura de segurança",
        "restore-point-phase-started" => "Criação do ponto de restauração iniciada",
        "restore-point-phase-completed" => "Ponto de restauração criado",
        "restore-point-phase-failed" => "Falha ao criar o ponto de restauração",
        "task-cancelled-by-user-after-restore-point-failure" => {
            "Tarefa cancelada após falha no ponto de restauração"
        }
        "user-approved-proceeding-without-restore-point" => {
            "Usuário autorizou continuar sem ponto de restauração"
        }
        "task-executor-completed" => "Execução concluída",
        "task-executor-failed" => "Falha no executor da tarefa",
        "registry-operation-failed" => "Falha na operação do Registro",
        "restore-point" => "Operação de ponto de restauração",
        "started" => "Comando iniciado",
        "finished" => "Comando finalizado",
        "failed" => "Falha no comando",
        "journal" => "Persistência do histórico de alterações",
        "confirmation-timeout" => "Tempo limite da confirmação atingido",
        _ => return message.to_string(),
    };
    let details = details
        .replace("task_id=", "tarefa=")
        .replace("pid=", "processo=")
        .replace("command=", "comando=")
        .replace("args=", "argumentos=")
        .replace("status=", "resultado=")
        .replace("output_bytes=", "bytes_de_saida=")
        .replace("output=", "saída=")
        .replace("persist_error=", "erro_de_persistência=")
        .replace("error=", "detalhe=")
        .replace("reason=", "motivo=")
        .replace("operation=", "operação=");
    if key == "restore-point" {
        return if details.starts_with("started") {
            format!(
                "Criação do ponto de restauração iniciada: {}",
                details.trim_start_matches("started").trim()
            )
        } else if details.starts_with("completed") {
            "Ponto de restauração criado com sucesso.".to_string()
        } else if details.starts_with("failed") {
            format!(
                "Falha ao criar o ponto de restauração: {}",
                details.trim_start_matches("failed").trim()
            )
        } else {
            format!("Ponto de restauração: {details}")
        };
    }
    if key == "journal" && details.starts_with("persist failed") {
        return format!(
            "Falha ao salvar o histórico de alterações: {}",
            details.trim_start_matches("persist failed").trim()
        );
    }
    if key == "journal" && details.starts_with("update failed after task error:") {
        return format!(
            "Falha ao atualizar o histórico após um erro na tarefa: {}",
            details
                .trim_start_matches("update failed after task error:")
                .trim()
        );
    }
    if details.is_empty() {
        label.to_string()
    } else {
        format!("{label}: {details}")
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ConfirmationWait {
    Answered(bool),
    TimedOut,
    Disconnected,
}

fn receive_confirmation(receiver: &mpsc::Receiver<bool>, timeout: Duration) -> ConfirmationWait {
    match receiver.recv_timeout(timeout) {
        Ok(response) => ConfirmationWait::Answered(response),
        Err(mpsc::RecvTimeoutError::Timeout) => ConfirmationWait::TimedOut,
        Err(mpsc::RecvTimeoutError::Disconnected) => ConfirmationWait::Disconnected,
    }
}

fn write_execution_log(execution_id: &str, message: &str) {
    let path = execution_log_path();
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let mut lines = message.lines();
        if let Some(first) = lines.next() {
            let humanized = humanize_execution_log(first);
            let _ = writeln!(
                file,
                "[{execution_id}] [{}] {}",
                local_timestamp(),
                humanized
            );
            for line in lines {
                let _ = writeln!(file, "    {line}");
            }
        } else {
            let _ = writeln!(file, "[{execution_id}] [{}]", local_timestamp());
        }
    }
}

pub(crate) fn write_cpu_diagnostic_log(session_id: &str, message: &str) -> Result<(), String> {
    let path = execution_log_path();
    let parent = path
        .parent()
        .ok_or_else(|| "Caminho do log sem diretório pai.".to_string())?;
    std::fs::create_dir_all(parent)
        .map_err(|error| format!("Não foi possível preparar os logs do QBoa: {error}"))?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|error| format!("Não foi possível abrir {}: {error}", path.display()))?;
    writeln!(file, "[{}] [CPU:{session_id}] {message}", local_timestamp())
        .and_then(|_| file.flush())
        .map_err(|error| format!("Não foi possível gravar o log de CPU: {error}"))
}

fn run_command(
    cmd: &str,
    args: &[&str],
    execution_id: &str,
    on_output: &mut dyn FnMut(&str),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    let mut command = Command::new(cmd);
    configure_hidden_console(&mut command);
    let mut child = command
        .env(
            "QBOA_CLEAN_BROWSER_CACHE",
            if BROWSER_CLEANUP_ENABLED.load(Ordering::Relaxed) {
                "1"
            } else {
                "0"
            },
        )
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Falha ao executar '{cmd}': {e}"))?;
    write_execution_log(
        execution_id,
        &format!("started pid={} command={} args={args:?}", child.id(), cmd),
    );
    safety_state()
        .lock()
        .unwrap()
        .set_process_id(execution_id, child.id());
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("'{cmd}' não forneceu stdout"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| format!("'{cmd}' não forneceu stderr"))?;
    let (sender, receiver) = mpsc::channel();

    let stdout_thread = forward_output(stdout, sender.clone());
    let stderr_thread = forward_output(stderr, sender.clone());
    drop(sender);

    let mut output = String::new();
    loop {
        while let Ok(line) = receiver.try_recv() {
            on_output(&line);
            output.push_str(&line);
            output.push('\n');
        }

        if is_cancelled() {
            match terminate_process_tree(&mut child) {
                Ok(()) => return Err(format!("Comando cancelado: {cmd}")),
                Err(error) => {
                    return Err(format!("Cancelamento não confirmado para {cmd}: {error}"))
                }
            }
        }

        if let Some(status) = child
            .try_wait()
            .map_err(|e| format!("Falha ao aguardar '{cmd}': {e}"))?
        {
            let _ = stdout_thread.join();
            let _ = stderr_thread.join();
            while let Ok(line) = receiver.try_recv() {
                on_output(&line);
                output.push_str(&line);
                output.push('\n');
            }
            write_execution_log(
                execution_id,
                &format!(
                    "finished pid={} status={status} output_bytes={}",
                    child.id(),
                    output.len()
                ),
            );
            if status.success() {
                return Ok(output);
            }
            write_execution_log(
                execution_id,
                &format!("failed command={cmd} output={output}"),
            );
            return Err(format!("Comando falhou ({cmd}):\n{output}"));
        }

        std::thread::sleep(Duration::from_millis(50));
    }
}

fn terminate_process_tree(child: &mut std::process::Child) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let status = match child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) => {
                let mut command = Command::new("taskkill");
                configure_hidden_console(&mut command);
                command
                    .args(["/PID", &child.id().to_string(), "/T", "/F"])
                    .status()
                    .map_err(|error| format!("Falha ao encerrar a árvore de processos: {error}"))?
            }
            Err(error) => {
                return Err(format!(
                    "Falha ao verificar o processo antes do cancelamento: {error}"
                ));
            }
        };
        if !status.success() {
            if child.try_wait().ok().flatten().is_some() {
                return Ok(());
            }
            return Err(
                "Não foi possível confirmar o encerramento da árvore de processos.".to_string(),
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        child
            .kill()
            .map_err(|error| format!("Falha ao cancelar processo: {error}"))?;
    }
    child
        .wait()
        .map_err(|error| format!("Falha ao aguardar processo cancelado: {error}"))?;
    Ok(())
}

fn run_powershell(
    script: &str,
    execution_id: &str,
    on_output: &mut dyn FnMut(&str),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    let utf8_script = format!(
        "[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false); $OutputEncoding = New-Object System.Text.UTF8Encoding($false); {script}"
    );
    run_command(
        "powershell",
        &[
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &utf8_script,
        ],
        execution_id,
        on_output,
        is_cancelled,
    )
}

fn report_system_compatibility(on_output: &mut dyn FnMut(&str)) -> bool {
    match system_compat::detect() {
        Ok(assessment) => {
            on_output(&format!("[Compatibilidade] {}", assessment.summary));
            for indicator in &assessment.indicators {
                on_output(&format!("[Compatibilidade] {indicator}"));
            }
            assessment.use_conservative_repair
        }
        Err(error) => {
            on_output(&format!(
                "[Compatibilidade] Não foi possível classificar o ambiente; tratando como restritivo e preservando a reversibilidade. Detalhe: {error}"
            ));
            true
        }
    }
}

fn cleanup_standard(
    task_id: &str,
    _execution_id: &str,
    on_output: &mut dyn FnMut(&str),
    is_cancelled: &dyn Fn() -> bool,
    apply_registry: &mut dyn FnMut(&str) -> Result<u64, String>,
) -> Result<String, String> {
    let output = cleanup_engine::cleanup_standard(
        on_output,
        is_cancelled,
        BROWSER_CLEANUP_ENABLED.load(Ordering::Relaxed),
    )?;
    let registry_keys_removed = apply_registry(task_id)?;
    let summary = "Faxina básica concluída: temporários, caches, histórico recente e lixeira.";
    let registry_metrics = format!("QBOA_METRICS files=0 bytes=0 registry={registry_keys_removed}");
    on_output(summary);
    on_output(&registry_metrics);
    Ok(format!("{output}\n{summary}\n{registry_metrics}"))
}

fn cleanup_heavy_temp(
    _execution_id: &str,
    on_output: &mut dyn FnMut(&str),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    cleanup_engine::cleanup_heavy_temp(on_output, is_cancelled)
}

fn cleanup_windows_update(
    _execution_id: &str,
    on_output: &mut dyn FnMut(&str),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    cleanup_engine::cleanup_windows_update(on_output, is_cancelled)
}

fn disable_telemetry_components(
    execution_id: &str,
    on_output: &mut dyn FnMut(&str),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    run_powershell(
        r#"
$ErrorActionPreference = 'Stop'
$failures = New-Object System.Collections.Generic.List[string]
$changed = 0
$skipped = 0

foreach ($serviceName in @('DiagTrack', 'dmwappushservice')) {
    try {
        $service = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
        if (-not $service) { $skipped++; continue }
        if ($service.Status -ne 'Stopped') {
            Stop-Service -Name $serviceName -Force -ErrorAction Stop
        }
        Set-Service -Name $serviceName -StartupType Disabled -ErrorAction Stop
        $verified = Get-CimInstance Win32_Service -Filter "Name='$serviceName'" -ErrorAction Stop
        if (-not $verified -or $verified.StartMode -ne 'Disabled' -or $verified.State -ne 'Stopped') {
            throw 'O Windows não confirmou o serviço parado e desativado.'
        }
        $changed++
        Write-Output "$($serviceName): parado e desativado."
    } catch {
        $failures.Add("Serviço $($serviceName): $($_.Exception.Message)")
    }
}

$scheduledTasks = @(
    [pscustomobject]@{ TaskPath = '\Microsoft\Windows\Application Experience\'; TaskName = 'Microsoft Compatibility Appraiser' },
    [pscustomobject]@{ TaskPath = '\Microsoft\Windows\Application Experience\'; TaskName = 'ProgramDataUpdater' },
    [pscustomobject]@{ TaskPath = '\Microsoft\Windows\Autochk\'; TaskName = 'Proxy' },
    [pscustomobject]@{ TaskPath = '\Microsoft\Windows\Customer Experience Improvement Program\'; TaskName = 'Consolidator' },
    [pscustomobject]@{ TaskPath = '\Microsoft\Windows\Customer Experience Improvement Program\'; TaskName = 'UsbCeip' },
    [pscustomobject]@{ TaskPath = '\Microsoft\Windows\Customer Experience Improvement Program\'; TaskName = 'KernelCeipTask' },
    [pscustomobject]@{ TaskPath = '\Microsoft\Windows\DiskDiagnostic\'; TaskName = 'Microsoft-Windows-DiskDiagnosticDataCollector' },
    [pscustomobject]@{ TaskPath = '\Microsoft\Windows\Feedback\Siuf\'; TaskName = 'DmClient' },
    [pscustomobject]@{ TaskPath = '\Microsoft\Windows\Feedback\Siuf\'; TaskName = 'DmClientOnScenarioDownload' }
)
foreach ($entry in $scheduledTasks) {
    $taskPath = $entry.TaskPath
    $taskName = $entry.TaskName
    try {
        $scheduled = Get-ScheduledTask -TaskPath $taskPath -TaskName $taskName -ErrorAction SilentlyContinue
        if (-not $scheduled) { $skipped++; continue }
        if ($scheduled.State -ne 'Disabled') {
            Disable-ScheduledTask -InputObject $scheduled -ErrorAction Stop | Out-Null
        }
        $verified = Get-ScheduledTask -TaskPath $taskPath -TaskName $taskName -ErrorAction Stop
        if ($verified.State -ne 'Disabled') {
            throw 'O Windows não confirmou a tarefa como desativada.'
        }
        $changed++
        Write-Output "$($taskPath)$($taskName): desativada."
    } catch {
        $failures.Add("Tarefa agendada $($taskPath)$($taskName): $($_.Exception.Message)")
    }
}

Write-Output ("Telemetria: {0} componente(s) confirmado(s), {1} não encontrado(s), {2} falha(s)." -f $changed, $skipped, $failures.Count)
foreach ($failure in $failures) { Write-Output $failure }
if ($failures.Count -gt 0) { exit 2 }
Write-Output 'As configurações de telemetria disponíveis foram aplicadas e verificadas.'
"#,
        execution_id,
        on_output,
        is_cancelled,
    )
}

fn disable_advanced_privacy(
    execution_id: &str,
    on_output: &mut dyn FnMut(&str),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    run_powershell(
        r#"
$ErrorActionPreference = 'Stop'
$failures = New-Object System.Collections.Generic.List[string]
$changed = 0
$skipped = 0
$policies = @(
    @{ Hive = 'LocalMachine'; Path = 'SOFTWARE\Policies\Microsoft\Windows\WindowsAI'; Name = 'DisableAIDataAnalysis'; Value = 1 },
    @{ Hive = 'CurrentUser'; Path = 'SOFTWARE\Policies\Microsoft\Windows\WindowsAI'; Name = 'DisableAIDataAnalysis'; Value = 1 },
    @{ Hive = 'LocalMachine'; Path = 'SOFTWARE\Policies\Microsoft\Windows\WindowsAI'; Name = 'AllowRecallEnablement'; Value = 0 },
    @{ Hive = 'CurrentUser'; Path = 'SOFTWARE\Policies\Microsoft\Windows\WindowsCopilot'; Name = 'TurnOffWindowsCopilot'; Value = 1 }
)
foreach ($policy in $policies) {
    try {
        $hive = [System.Enum]::Parse([Microsoft.Win32.RegistryHive], [string]$policy.Hive)
        $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey($hive, [Microsoft.Win32.RegistryView]::Default)
        $key = $base.CreateSubKey($policy.Path)
        if (-not $key) { throw 'Não foi possível abrir/criar a chave de política.' }
        $key.SetValue($policy.Name, [int]$policy.Value, [Microsoft.Win32.RegistryValueKind]::DWord)
        $key.Dispose()
        $verifyKey = $base.OpenSubKey($policy.Path)
        $actual = $verifyKey.GetValue($policy.Name, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $verifyKey.Dispose()
        if ($null -eq $actual -or [int]$actual -ne [int]$policy.Value) {
            throw 'A leitura de confirmação não corresponde ao valor solicitado.'
        }
        $changed++
        Write-Output "$($policy.Hive)\$($policy.Path)\$($policy.Name): aplicado e verificado."
        $base.Dispose()
    } catch {
        $failures.Add("$($policy.Hive)\$($policy.Path)\$($policy.Name): $($_.Exception.Message)")
    }
}

try {
    $feature = Get-WindowsOptionalFeature -Online -FeatureName 'Recall' -ErrorAction SilentlyContinue
    if (-not $feature) {
        $skipped++
        Write-Output 'Recall: recurso não disponível nesta edição/versão do Windows.'
    } elseif ($feature.State -eq 'Enabled') {
        Disable-WindowsOptionalFeature -Online -FeatureName 'Recall' -NoRestart -ErrorAction Stop | Out-Null
        $verifiedFeature = Get-WindowsOptionalFeature -Online -FeatureName 'Recall' -ErrorAction Stop
        if ($verifiedFeature.State -eq 'Enabled') {
            throw 'O Windows ainda informa que o recurso Recall está habilitado.'
        }
        $changed++
        Write-Output "Recall: desativado (estado final: $($verifiedFeature.State))."
    } else {
        $skipped++
        Write-Output "Recall: já estava desativado (estado: $($feature.State))."
    }
} catch {
    $failures.Add("Recurso Recall: $($_.Exception.Message)")
}

Write-Output ("Privacidade avançada: {0} configuração(ões) aplicadas, {1} item(ns) não aplicável(is), {2} falha(s)." -f $changed, $skipped, $failures.Count)
foreach ($failure in $failures) { Write-Output $failure }
if ($failures.Count -gt 0) { exit 2 }
Write-Output 'As políticas de privacidade avançada foram aplicadas e verificadas. Algumas podem exigir sair da sessão ou reiniciar o Windows.'
"#,
        execution_id,
        on_output,
        is_cancelled,
    )
}

fn disable_diagnostic_tasks(
    execution_id: &str,
    on_output: &mut dyn FnMut(&str),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    run_powershell(
        r#"foreach ($task in @('\Microsoft\Windows\Application Experience\Microsoft Compatibility Appraiser','\Microsoft\Windows\Application Experience\ProgramDataUpdater','\Microsoft\Windows\Autochk\Proxy')) { $path = [System.IO.Path]::GetDirectoryName($task) + '\'; $name = [System.IO.Path]::GetFileName($task); Disable-ScheduledTask -TaskPath $path -TaskName $name -ErrorAction Stop | Out-Null }; Write-Output 'Tarefas de diagnóstico desativadas.';"#,
        execution_id,
        on_output,
        is_cancelled,
    )
}

fn run_system_command(
    command_name: &str,
    args: &[&str],
    execution_id: &str,
    on_output: &mut dyn FnMut(&str),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    run_command(command_name, args, execution_id, on_output, is_cancelled)
}

fn should_schedule_shutdown(enabled: bool, execution_status: &str) -> bool {
    enabled && matches!(execution_status, "completed" | "partial")
}

#[cfg(target_os = "windows")]
fn schedule_shutdown() -> Result<(), String> {
    Command::new("shutdown")
        .args(["/s", "/t", "30", "/c", "Qboa Digital concluiu a tarefa."])
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Não foi possível agendar o desligamento: {error}"))
}

#[cfg(not(target_os = "windows"))]
fn schedule_shutdown() -> Result<(), String> {
    Err("Desligamento automático só está disponível no Windows.".to_string())
}

fn resolve_task(task_id: &str) -> Result<Option<Task>, String> {
    let registry = TaskRegistry::try_new()?;
    Ok(registry.resolve(task_id).cloned())
}

#[cfg(target_os = "windows")]
fn apply_registry_task(
    task_id: &str,
    execution_id: &str,
    snapshot_location: &str,
) -> Result<ChangeRecord, String> {
    let catalog = TaskRegistry::try_new()?;
    let mut backend = registry_executor::PowerShellRegistryBackend;
    // A cópia permite que cancel_task atualize o sinal de cancelamento enquanto
    // o executor do Registro aguarda o PowerShell. O journal é persistido pelo
    // executor e o estado em memória recebe o resultado ao final.
    let mut safety = safety_state().lock().unwrap().clone();
    let result = registry_executor::execute_registry_task(
        task_id,
        &catalog,
        execution_id,
        snapshot_location,
        &mut safety,
        &mut backend,
    );
    if result.is_ok() {
        safety_state().lock().unwrap().changes = safety.changes.clone();
    }
    result
}

#[cfg(not(target_os = "windows"))]
fn apply_registry_task(
    task_id: &str,
    _execution_id: &str,
    _snapshot_location: &str,
) -> Result<ChangeRecord, String> {
    Err(format!(
        "Executor de Registro só está disponível no Windows: {task_id}"
    ))
}

#[cfg(target_os = "windows")]
fn apply_cleanup_findings(
    profile: &str,
    on_output: &mut dyn FnMut(&str),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<cleanup_findings::CleanupExecutionReport, String> {
    let mut backend = cleanup_findings::WindowsCleanupFindingBackend;
    let scan_result = {
        let mut report_progress = |message: String| on_output(&message);
        cleanup_findings::cleanup_profile_with_progress(
            &mut backend,
            profile,
            is_cancelled,
            &mut report_progress,
        )
    };
    match scan_result {
        Ok(report) => {
            on_output(&format!(
                "Varredura integrada ({profile}): {} arquivos removidos, {} entradas de Registro excluídas, {} falha(s).",
                report.files_removed, report.registry_entries_removed, report.failures
            ));
            for failure in &report.failure_details {
                on_output(&format!("Falha ao corrigir achado: {failure}"));
            }
            on_output(&format!(
                "QBOA_METRICS files={} bytes={} registry={}",
                report.files_removed, report.bytes_freed, report.registry_entries_removed
            ));
            Ok(report)
        }
        Err(error) if is_cancelled() => Err(error),
        Err(error) => {
            on_output(&format!(
                "A varredura integrada não pôde ser concluída: {error}. A limpeza principal continuará."
            ));
            Ok(cleanup_findings::CleanupExecutionReport {
                failures: 1,
                ..Default::default()
            })
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn apply_cleanup_findings(
    _profile: &str,
    _on_output: &mut dyn FnMut(&str),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<cleanup_findings::CleanupExecutionReport, String> {
    if is_cancelled() {
        return Err("Tarefa cancelada pelo usuário durante a varredura integrada.".to_string());
    }
    Ok(cleanup_findings::CleanupExecutionReport::default())
}

fn findings_summary(report: &cleanup_findings::CleanupExecutionReport) -> String {
    format!(
        "Varredura integrada: {} arquivos removidos, {} entradas de Registro excluídas, {} falha(s).\nQBOA_METRICS files={} bytes={} registry={}",
        report.files_removed,
        report.registry_entries_removed,
        report.failures,
        report.files_removed,
        report.bytes_freed,
        report.registry_entries_removed
    )
}

fn count_mru_registry_keys(snapshot_location: &str) -> u64 {
    let Ok(contents) = std::fs::read(snapshot_location) else {
        return 0;
    };
    let Ok(snapshot) = serde_json::from_slice::<serde_json::Value>(&contents) else {
        return 0;
    };
    let Some(entries) = snapshot
        .get("registry")
        .and_then(serde_json::Value::as_array)
    else {
        return 0;
    };
    let roots = [
        r"software\microsoft\windows\currentversion\explorer\recentdocs",
        r"software\microsoft\windows\currentversion\explorer\runmru",
        r"software\microsoft\windows\currentversion\explorer\typedpaths",
    ];
    let mut paths = std::collections::HashSet::new();
    for entry in entries {
        let hive = entry
            .get("hive")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let path = entry
            .get("path")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let normalized = path.to_ascii_lowercase();
        if hive.eq_ignore_ascii_case("CurrentUser")
            && roots
                .iter()
                .any(|root| normalized == *root || normalized.starts_with(&format!("{root}\\")))
        {
            paths.insert(normalized);
        }
    }
    paths.len() as u64
}

fn parse_cleanup_metrics(output: &str) -> (u64, u64, u64, u64) {
    let mut files = 0u64;
    let mut bytes = 0u64;
    let mut registry = 0u64;
    let mut failures = 0u64;
    let mut seen_failure_lines = std::collections::HashSet::new();
    for line in output.lines() {
        if line.contains("QBOA_METRICS") {
            for field in line.split_whitespace() {
                if let Some(value) = field.strip_prefix("files=") {
                    files = files.saturating_add(value.parse().unwrap_or(0));
                } else if let Some(value) = field.strip_prefix("bytes=") {
                    bytes = bytes.saturating_add(value.parse().unwrap_or(0));
                } else if let Some(value) = field.strip_prefix("registry=") {
                    registry = registry.saturating_add(value.parse().unwrap_or(0));
                }
            }
        }
        if line.contains("falha(s)") && seen_failure_lines.insert(line.trim().to_string()) {
            let parts = line.split_whitespace().collect::<Vec<_>>();
            let count = parts
                .iter()
                .position(|part| part.contains("falha(s)"))
                .and_then(|index| index.checked_sub(1))
                .and_then(|index| {
                    parts[index]
                        .trim_matches(|ch: char| !ch.is_ascii_digit())
                        .parse::<u64>()
                        .ok()
                })
                .unwrap_or(0);
            failures = failures.saturating_add(count);
        }
        // O resumo final é a fonte agregada: usa max para não contar duas vezes
        // falhas que já apareceram nas mensagens individuais das etapas.
        if let Some((_, count)) = line.split_once("Total de erros durante execução:") {
            let summary_failures = count.trim().parse::<u64>().unwrap_or(0);
            failures = failures.max(summary_failures);
        }
    }
    (files, bytes, registry, failures)
}

fn format_cleanup_summary(
    files: u64,
    bytes: u64,
    registry: u64,
    failures: u64,
    elapsed_label: &str,
) -> String {
    let registry_label = if registry == 1 {
        "chave/entrada de Registro excluída"
    } else {
        "chaves/entradas de Registro excluídas"
    };
    format!(
        "\n\n=================\nRESUMO DA EXECUÇÃO\n=================\n\n- {files} arquivos removidos\n- {registry} {registry_label}\n- {:.1} MB liberados (estimativa)\n- Tempo de execução: {elapsed_label}\n\n- Total de erros durante execução: {failures}",
        bytes as f64 / 1_000_000.0
    )
}

fn clean_final_cleanup_output(output: &str) -> String {
    output
        .lines()
        .filter(|line| {
            let line = line.trim();
            let is_progress_bar = line.starts_with('[')
                && line.ends_with(']')
                && line.contains('%')
                && line.chars().all(|character| {
                    character.is_ascii_digit() || "[]=%>.- , ".contains(character)
                });
            !is_progress_bar
                && !line.contains("QBOA_METRICS")
                && !line.starts_with("Limpeza padrão:")
                && !line.starts_with("Limpeza leve:")
                && !line.starts_with("Limpeza média:")
                && !line.starts_with("Limpeza pesada:")
                && !line.starts_with("Lixeira não esvaziada:")
                && !line.starts_with("Varredura integrada:")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn execute_task(
    task: &Task,
    execution_id: &str,
    on_output: &mut dyn FnMut(&str),
    is_cancelled: &dyn Fn() -> bool,
    apply_registry: &mut dyn FnMut(&str) -> Result<u64, String>,
    reset_base_authorized: bool,
) -> Result<String, String> {
    if is_cancelled() {
        return Err("Tudo bem, a tarefa foi interrompida a seu pedido.".to_string());
    }
    match task.id.as_str() {
        "limpeza_leve" => {
            on_output(
                "[Etapa 1/1] Limpando temporários, caches básicos, histórico recente e lixeira...",
            );
            cleanup_standard(
                &task.id,
                execution_id,
                on_output,
                is_cancelled,
                apply_registry,
            )
        }
        "limpeza_media" => {
            on_output("[Etapa 1/4] Executando a limpeza segura de temporários, caches básicos e lixeira...");
            let part_1 = cleanup_standard(
                &task.id,
                execution_id,
                on_output,
                is_cancelled,
                apply_registry,
            )?;
            on_output("[Etapa 2/4] Limpando somente o cache de downloads do Windows Update...");
            let part_2 = cleanup_windows_update(execution_id, on_output, is_cancelled)?;
            on_output(
                "[Etapa 3/4] Limpando caches regeneráveis conhecidos dos aplicativos Adobe...",
            );
            let part_3 = cleanup_engine::cleanup_adobe_caches(on_output, is_cancelled)?;
            on_output("[Etapa 4/4] Removendo somente atalhos quebrados e associações inválidas confirmadas...");
            let findings = apply_cleanup_findings("complete", on_output, is_cancelled)?;
            Ok(format!(
                "{part_1}\n{part_2}\n{part_3}\n{}",
                findings_summary(&findings)
            ))
        }
        "limpeza_pesada" => {
            let conservative_repair = report_system_compatibility(on_output);
            if conservative_repair {
                on_output("[Compatibilidade] Ambiente modificado/restritivo detectado. O DISM /ResetBase será omitido para preservar a possibilidade de reverter atualizações.");
            }
            if let Err(error) = validate_reset_base_authorization(
                &task.id,
                conservative_repair,
                reset_base_authorized,
            ) {
                on_output("[Preparação] /ResetBase não autorizado; a limpeza pesada será cancelada antes de começar.");
                return Err(error);
            }
            on_output("[Etapa 1/8] Limpando temporários, caches básicos e lixeira...");
            let part_1 = cleanup_standard(
                &task.id,
                execution_id,
                on_output,
                is_cancelled,
                apply_registry,
            )?;
            on_output("[Etapa 2/8] Limpando caches Adobe regeneráveis conhecidos...");
            let part_adobe = cleanup_engine::cleanup_adobe_caches(on_output, is_cancelled)?;
            on_output(
                "[Etapa 3/8] Limpando Prefetch, temporários avançados e relatórios de falha...",
            );
            let part_2 = cleanup_heavy_temp(execution_id, on_output, is_cancelled)?;
            on_output("[Etapa 4/8] Processando o cache de downloads do Windows Update...");
            let part_3 = cleanup_windows_update(execution_id, on_output, is_cancelled)?;
            on_output("[Etapa 5/8] Removendo atalhos quebrados, associações inválidas e entradas órfãs confirmadas...");
            let findings = apply_cleanup_findings("deep", on_output, is_cancelled)?;
            on_output("[Etapa 6/8] Reparando a imagem do Windows com DISM RestoreHealth...");
            let part_4 = run_system_command(
                "dism",
                &["/Online", "/Cleanup-Image", "/RestoreHealth"],
                execution_id,
                on_output,
                is_cancelled,
            )?;
            let part_5 = if conservative_repair {
                on_output("[Etapa 7/8] /ResetBase omitido: o ambiente foi classificado como modificado/restritivo.");
                "DISM /ResetBase omitido por compatibilidade; as atualizações continuam reversíveis.".to_string()
            } else if reset_base_authorized {
                on_output("[Etapa 7/8] Executando DISM StartComponentCleanup /ResetBase após autorização explícita na preparação...");
                run_system_command(
                    "dism",
                    &[
                        "/Online",
                        "/Cleanup-Image",
                        "/StartComponentCleanup",
                        "/ResetBase",
                    ],
                    execution_id,
                    on_output,
                    is_cancelled,
                )?
            } else {
                unreachable!("a autorização do /ResetBase foi validada antes da primeira etapa");
            };
            on_output("[Etapa 8/8] Verificando arquivos protegidos com SFC...");
            let part_6 =
                run_system_command("sfc", &["/scannow"], execution_id, on_output, is_cancelled)?;
            Ok(format!(
                "{part_1}\n{part_adobe}\n{part_2}\n{part_3}\n{}\n{part_4}\n{part_5}\n{part_6}",
                findings_summary(&findings)
            ))
        }
        "desengordurar_telemetria" => {
            apply_registry(&task.id)?;
            if is_cancelled() {
                return Err("Tarefa cancelada pelo usuário.".to_string());
            }
            disable_telemetry_components(execution_id, on_output, is_cancelled)
        }
        "desengordurar_telemetria_avancada" => {
            disable_advanced_privacy(execution_id, on_output, is_cancelled)
        }
        "desengordurar_tarefas" => disable_diagnostic_tasks(execution_id, on_output, is_cancelled),
        "limpeza_windows_update" => cleanup_windows_update(execution_id, on_output, is_cancelled),
        "limpeza_historico_navegadores" => cleanup_engine::cleanup_browser_history(
            on_output,
            is_cancelled,
            BROWSER_CLEANUP_ENABLED.load(Ordering::Relaxed),
        ),
        "diagnostico_dism_scan" => run_system_command(
            "dism",
            &["/Online", "/Cleanup-Image", "/ScanHealth"],
            execution_id,
            on_output,
            is_cancelled,
        ),
        "diagnostico_dism_restore" => {
            report_system_compatibility(on_output);
            run_system_command(
                "dism",
                &["/Online", "/Cleanup-Image", "/RestoreHealth"],
                execution_id,
                on_output,
                is_cancelled,
            )
        }
        "diagnostico_sfc" => {
            run_system_command("sfc", &["/scannow"], execution_id, on_output, is_cancelled)
        }
        "diagnostico_informacoes" => {
            run_system_command("systeminfo", &[], execution_id, on_output, is_cancelled)
        }
        _ => Err(format!("Task não implementada: {}", task.id)),
    }
}

fn task_risk_label(task: &Task) -> &'static str {
    task.risk.as_str()
}

#[tauri::command]
async fn get_tasks() -> Result<Vec<Task>, String> {
    Ok(TaskRegistry::try_new()?.list())
}

#[tauri::command]
async fn respond_restore_point_failure(execution_id: String, proceed: bool) -> Result<(), String> {
    let sender = restore_point_responses()
        .lock()
        .unwrap()
        .remove(&execution_id)
        .ok_or_else(|| {
            "A confirmação do ponto de restauração expirou ou não está mais pendente.".to_string()
        })?;
    sender
        .send(proceed)
        .map_err(|_| "Não foi possível enviar a resposta para a tarefa.".to_string())
}

fn reset_base_confirmation_required(task_id: &str, conservative_repair: bool) -> bool {
    task_id == "limpeza_pesada" && !conservative_repair
}

fn validate_reset_base_authorization(
    task_id: &str,
    conservative_repair: bool,
    authorized: bool,
) -> Result<(), String> {
    if reset_base_confirmation_required(task_id, conservative_repair) && !authorized {
        return Err(
            "A limpeza pesada exige autorização prévia para o DISM /ResetBase.".to_string(),
        );
    }
    Ok(())
}

#[tauri::command]
async fn prepare_cleanup(task_id: String) -> Result<CleanupPreparation, String> {
    let task = resolve_task(&task_id)?.ok_or_else(|| format!("Tarefa desconhecida: {task_id}"))?;
    if task.module == task_registry::TaskModule::Diagnostic {
        return Err("Diagnósticos não utilizam a preparação de limpeza/manutenção.".to_string());
    }

    let conservative_repair = system_compat::detect()
        .map(|assessment| assessment.use_conservative_repair)
        .unwrap_or(true);
    let reset_base_required = reset_base_confirmation_required(&task_id, conservative_repair);
    let restore_point_required = task.creates_restore_point || task.risk.requires_restore_point();
    let restore_point = if restore_point_required {
        let mut manager = safety_state().lock().unwrap().clone();
        Some(
            manager.create_restore_point(&format!("Qboa Digital — Antes da tarefa: {}", task.name)),
        )
    } else {
        None
    };

    let token = format!(
        "prep-{}-{}",
        std::process::id(),
        PREPARATION_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let restore_point_created = matches!(&restore_point, Some(Ok(_)));
    let restore_point_error = restore_point
        .as_ref()
        .and_then(|result| result.as_ref().err().cloned());

    let mut preparations = prepared_cleanups().lock().unwrap();
    preparations.retain(|_, prepared| prepared.created_at.elapsed() < PREPARATION_TOKEN_TTL);
    if preparations.len() >= MAX_PREPARED_CLEANUPS {
        if let Some(oldest_token) = preparations
            .iter()
            .min_by_key(|(_, prepared)| prepared.created_at)
            .map(|(token, _)| token.clone())
        {
            preparations.remove(&oldest_token);
        }
    }
    preparations.insert(
        token.clone(),
        PreparedCleanup {
            task_id,
            created_at: Instant::now(),
            reset_base_required,
            restore_point_required,
            restore_point,
        },
    );

    Ok(CleanupPreparation {
        token,
        reset_base_required,
        restore_point_required,
        restore_point_created,
        restore_point_error,
    })
}

#[tauri::command]
async fn cancel_cleanup_preparation(token: String) -> Result<(), String> {
    prepared_cleanups()
        .lock()
        .unwrap()
        .remove(&token)
        .map(|_| ())
        .ok_or_else(|| "A preparação já expirou ou foi utilizada.".to_string())
}

#[tauri::command]
async fn set_shutdown_on_complete(enabled: bool) -> Result<(), String> {
    SHUTDOWN_ON_COMPLETE.store(enabled, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
async fn run_task(
    app: AppHandle,
    task_id: String,
    shutdown_on_complete: bool,
    reset_base_authorized: bool,
    preparation_token: Option<String>,
    proceed_without_restore_point: bool,
) -> Result<TaskResult, String> {
    let registry = TaskRegistry::try_new()?;
    let task = registry
        .resolve(&task_id)
        .cloned()
        .ok_or_else(|| format!("Tarefa desconhecida: {task_id}"))?;
    let prepared_cleanup = if !requires_cleanup_preparation(&task) {
        if preparation_token.is_some() {
            return Err("Diagnósticos não aceitam token de preparação de limpeza.".to_string());
        }
        None
    } else {
        let token = preparation_token.as_deref().ok_or_else(|| {
            "A tarefa precisa passar pela preparação antes de iniciar.".to_string()
        })?;
        Some(take_prepared_cleanup(
            token,
            &task_id,
            proceed_without_restore_point,
        )?)
    };

    let conservative_repair = prepared_cleanup
        .as_ref()
        .map(|prepared| !prepared.reset_base_required)
        .unwrap_or_else(|| {
            system_compat::detect()
                .map(|assessment| assessment.use_conservative_repair)
                .unwrap_or(true)
        });
    validate_reset_base_authorization(&task_id, conservative_repair, reset_base_authorized)?;
    let restore_point_created = prepared_cleanup
        .as_ref()
        .map(|prepared| prepared.restore_point.is_some())
        .unwrap_or(task.creates_restore_point || task.risk.requires_restore_point());
    let execution = start_task(
        app,
        task.clone(),
        shutdown_on_complete,
        reset_base_authorized,
        prepared_cleanup,
    )?;
    let result = task_result(&task, &execution.execution_id, restore_point_created);
    Ok(result)
}

fn task_result(task: &Task, execution_id: &str, restore_point_created: bool) -> TaskResult {
    let task_risk = task_risk_label(task).to_string();
    TaskResult {
        ok: true,
        output: format!("Tarefa iniciada: {}", task.name),
        task_id: task.id.clone(),
        execution_id: execution_id.to_string(),
        risk: task_risk,
        restore_point_created,
        change_id: None,
    }
}

fn start_task(
    app: AppHandle,
    task: Task,
    shutdown_on_complete: bool,
    reset_base_authorized: bool,
    prepared_cleanup: Option<PreparedCleanupExecution>,
) -> Result<safety::ExecutionHandle, String> {
    let _start_guard = operation_start_gate()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    SHUTDOWN_ON_COMPLETE.store(shutdown_on_complete, Ordering::Relaxed);
    if memory_test::session::is_active() {
        return Err(
            "O teste de integridade da RAM está em andamento. Aguarde ou cancele a sessão antes de iniciar outra tarefa."
                .to_string(),
        );
    }
    if cpu_diagnostic::is_active() {
        return Err(
            "O diagnóstico de CPU está em andamento. Aguarde ou cancele o teste antes de iniciar uma tarefa de limpeza/manutenção."
                .to_string(),
        );
    }
    let task_id_for_spawn = task.id.clone();
    let app_for_spawn = app.clone();
    let task_name = task.name.clone();
    let task_risk = task_risk_label(&task).to_string();
    let task_for_spawn = task.clone();
    let task_risk_for_spawn = task_risk.clone();
    let prepared_cleanup_for_spawn = prepared_cleanup.clone();

    let execution = safety_state()
        .lock()
        .unwrap()
        .try_register_execution(&task_id_for_spawn)?;
    let execution_id = execution.execution_id.clone();
    let execution_id_for_spawn = execution_id.clone();

    tauri::async_runtime::spawn(async move {
        let cleanup_lifecycle = if task_for_spawn.module == task_registry::TaskModule::Diagnostic {
            None
        } else {
            Some(Arc::new(Mutex::new(
                operation_contracts::CleanupExecutionLifecycle::new(
                    &task_id_for_spawn,
                    &execution_id_for_spawn,
                ),
            )))
        };
        if let Err(error) = transition_cleanup_lifecycle(
            &cleanup_lifecycle,
            operation_contracts::CleanupExecutionState::Running,
        ) {
            write_execution_log(
                &execution_id_for_spawn,
                &format!("cleanup-contract-start-failed error={error}"),
            );
            safety_state()
                .lock()
                .unwrap()
                .finish_execution(&execution_id_for_spawn, "failed");
            return;
        }
        let snapshot_location = if task_for_spawn.reversible
            || task_for_spawn.executor == task_registry::ExecutorType::Registry
        {
            write_execution_log(&execution_id_for_spawn, "snapshot-started");
            let snapshot_manager = safety_state().lock().unwrap().clone();
            match snapshot_manager.capture_snapshot(&task_for_spawn.id) {
                Ok(location) => Some(location),
                Err(error) => {
                    write_execution_log(
                        &execution_id_for_spawn,
                        &format!("snapshot-failed error={error}"),
                    );
                    safety_state()
                        .lock()
                        .unwrap()
                        .finish_execution(&execution_id_for_spawn, "failed");
                    if let Err(contract_error) = finish_cleanup_lifecycle(
                        &cleanup_lifecycle,
                        operation_contracts::CleanupExecutionState::Failed,
                        error.clone(),
                        None,
                    ) {
                        write_execution_log(
                            &execution_id_for_spawn,
                            &format!("cleanup-contract-finalization-failed error={contract_error}"),
                        );
                    }
                    emit_event(
                        &app_for_spawn,
                        "task-error",
                        &task_id_for_spawn,
                        &execution_id_for_spawn,
                        &error,
                        false,
                        None,
                        &task_risk_for_spawn,
                    );
                    return;
                }
            }
        } else {
            None
        };

        let restore_point = if let Some(prepared) = prepared_cleanup_for_spawn {
            if let Some(point) = prepared.restore_point {
                write_execution_log(&execution_id_for_spawn, "restore-point-preflight-completed");
                emit_event(
                    &app_for_spawn,
                    "restore-point-created",
                    &task_id_for_spawn,
                    &execution_id_for_spawn,
                    &point,
                    true,
                    Some("100%"),
                    &task_risk_for_spawn,
                );
                Some(point)
            } else {
                if let Some(error) = prepared.restore_point_error {
                    write_execution_log(
                        &execution_id_for_spawn,
                        &format!("restore-point-preflight-failed-authorized error={error}"),
                    );
                    emit_event(
                        &app_for_spawn,
                        "task-output",
                        &task_id_for_spawn,
                        &execution_id_for_spawn,
                        "Aviso: prosseguindo sem ponto de restauração após autorização explícita; não será possível usar esse ponto para reverter alterações.",
                        true,
                        None,
                        &task_risk_for_spawn,
                    );
                } else if prepared.restore_point_required {
                    write_execution_log(
                        &execution_id_for_spawn,
                        "restore-point-preflight-missing-result",
                    );
                    emit_event(
                        &app_for_spawn,
                        "task-error",
                        &task_id_for_spawn,
                        &execution_id_for_spawn,
                        "A preparação terminou sem um resultado válido do ponto de restauração.",
                        false,
                        None,
                        &task_risk_for_spawn,
                    );
                    safety_state()
                        .lock()
                        .unwrap()
                        .finish_execution(&execution_id_for_spawn, "failed");
                    let _ = finish_cleanup_lifecycle(
                        &cleanup_lifecycle,
                        operation_contracts::CleanupExecutionState::Failed,
                        "Preparação de proteção incompleta.",
                        None,
                    );
                    return;
                }
                None
            }
        } else {
            if task_for_spawn.creates_restore_point || task_for_spawn.risk.requires_restore_point()
            {
                write_execution_log(&execution_id_for_spawn, "restore-point-phase-started");
                let mut restore_point_manager = safety_state().lock().unwrap().clone();
                match restore_point_manager.create_restore_point(&format!(
                    "Qboa Digital — Antes da tarefa: {}",
                    task_for_spawn.name
                )) {
                    Ok(point) => {
                        write_execution_log(
                            &execution_id_for_spawn,
                            "restore-point-phase-completed",
                        );
                        emit_event(
                            &app_for_spawn,
                            "restore-point-created",
                            &task_id_for_spawn,
                            &execution_id_for_spawn,
                            &point,
                            true,
                            Some("100%"),
                            &task_risk_for_spawn,
                        );
                        Some(point)
                    }
                    Err(err) => {
                        write_execution_log(
                            &execution_id_for_spawn,
                            &format!("restore-point-phase-failed error={err}"),
                        );
                        let (sender, receiver) = mpsc::channel();
                        restore_point_responses()
                            .lock()
                            .unwrap()
                            .insert(execution_id_for_spawn.clone(), sender);
                        if let Err(error) = transition_cleanup_lifecycle(
                            &cleanup_lifecycle,
                            operation_contracts::CleanupExecutionState::AwaitingConfirmation,
                        ) {
                            write_execution_log(
                                &execution_id_for_spawn,
                                &format!("cleanup-contract-confirmation-failed error={error}"),
                            );
                        }
                        emit_event(
                            &app_for_spawn,
                            "restore-point-confirmation-required",
                            &task_id_for_spawn,
                            &execution_id_for_spawn,
                            &format!(
                                "Não consegui criar um ponto de restauração: {err}\nQuer continuar mesmo assim?"
                            ),
                            false,
                            None,
                            &task_risk_for_spawn,
                        );
                        let proceed = match receive_confirmation(
                            &receiver,
                            Duration::from_secs(300),
                        ) {
                            ConfirmationWait::Answered(response) => response,
                            ConfirmationWait::TimedOut => {
                                write_execution_log(
                                    &execution_id_for_spawn,
                                    "confirmation-timeout tipo=ponto-de-restauracao; decisão=cancelar",
                                );
                                false
                            }
                            ConfirmationWait::Disconnected => false,
                        };
                        restore_point_responses()
                            .lock()
                            .unwrap()
                            .remove(&execution_id_for_spawn);
                        if proceed {
                            if let Err(error) = transition_cleanup_lifecycle(
                                &cleanup_lifecycle,
                                operation_contracts::CleanupExecutionState::Running,
                            ) {
                                write_execution_log(
                                    &execution_id_for_spawn,
                                    &format!("cleanup-contract-resume-failed error={error}"),
                                );
                            }
                        }
                        if !proceed {
                            write_execution_log(
                                &execution_id_for_spawn,
                                "task-cancelled-by-user-after-restore-point-failure",
                            );
                            safety_state()
                                .lock()
                                .unwrap()
                                .finish_execution(&execution_id_for_spawn, "cancelled");
                            if let Err(error) = finish_cleanup_lifecycle(
                                &cleanup_lifecycle,
                                operation_contracts::CleanupExecutionState::Cancelled,
                                "Execução cancelada após falha na criação do ponto de restauração.",
                                None,
                            ) {
                                write_execution_log(
                                    &execution_id_for_spawn,
                                    &format!("cleanup-contract-finalization-failed error={error}"),
                                );
                            }
                            emit_event(
                                &app_for_spawn,
                                "task-cancelled",
                                &task_id_for_spawn,
                                &execution_id_for_spawn,
                                "Tudo bem, cancelei. O ponto de restauração não foi criado.",
                                false,
                                None,
                                &task_risk_for_spawn,
                            );
                            return;
                        }
                        write_execution_log(
                            &execution_id_for_spawn,
                            "user-approved-proceeding-without-restore-point",
                        );
                        emit_event(
                            &app_for_spawn,
                            "task-output",
                            &task_id_for_spawn,
                            &execution_id_for_spawn,
                            "Aviso: prosseguindo sem ponto de restauração; não será possível usar esse ponto para reverter alterações.",
                            true,
                            None,
                            &task_risk_for_spawn,
                        );
                        None
                    }
                }
            } else {
                None
            }
        };

        write_execution_log(
            &execution_id_for_spawn,
            &format!("task-started task_id={task_id_for_spawn}"),
        );
        emit_event(
            &app_for_spawn,
            "task-started",
            &task_id_for_spawn,
            &execution_id_for_spawn,
            &task_name,
            true,
            None,
            &task_risk_for_spawn,
        );

        if let Err(error) = record_cleanup_progress(
            &cleanup_lifecycle,
            operation_contracts::CleanupProgress {
                current: None,
                total: None,
                percent: Some(0),
                stage: "Preparação".into(),
                message: "Preparando tudo com cuidado e verificando possíveis riscos.".into(),
            },
        ) {
            write_execution_log(
                &execution_id_for_spawn,
                &format!("cleanup-contract-progress-rejected error={error}"),
            );
        }
        emit_event(
            &app_for_spawn,
            "task-progress",
            &task_id_for_spawn,
            &execution_id_for_spawn,
            "Preparando tudo com cuidado e verificando possíveis riscos.",
            true,
            Some("0%"),
            &task_risk_for_spawn,
        );

        let app_for_output = app_for_spawn.clone();
        let task_id_for_output = task_id_for_spawn.clone();
        let execution_id_for_output = execution_id_for_spawn.clone();
        let task_risk_for_output = task_risk_for_spawn.clone();
        let mut streamed_output = String::new();
        let mut cleanup_step: Option<(u32, u32)> = None;
        let mut tool_percent = 0u32;
        let mut tool_progress_active = false;
        let mut dism_stage_label = String::new();
        let mut last_cleanup_percent = 0u32;
        let mut on_output = |line: &str| {
            streamed_output.push_str(line);
            streamed_output.push('\n');

            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("[Etapa ") {
                if let Some((position, description)) = rest.split_once("] ") {
                    if let Some((current, total)) = position.split_once('/') {
                        if let (Ok(current), Ok(total)) =
                            (current.parse::<u32>(), total.parse::<u32>())
                        {
                            if total > 0 && current > 0 && current <= total {
                                cleanup_step = Some((current, total));
                                tool_percent = 0;
                                let normalized_description = description.to_ascii_lowercase();
                                tool_progress_active = normalized_description.contains("dism")
                                    || normalized_description.contains("sfc")
                                    || normalized_description.contains("integridade");
                                dism_stage_label = description.trim_end_matches("...").to_string();
                                let percent =
                                    cleanup_progress::cleanup_progress_percent(current, total, 0.0)
                                        .max(last_cleanup_percent);
                                last_cleanup_percent = percent;
                                let friendly = description.trim_end_matches("...");
                                if let Err(error) = record_cleanup_progress(
                                    &cleanup_lifecycle,
                                    operation_contracts::CleanupProgress {
                                        current: Some(current),
                                        total: Some(total),
                                        percent: Some(percent.min(100) as u8),
                                        stage: friendly.to_string(),
                                        message: format!("Passo {current}/{total} · {friendly}"),
                                    },
                                ) {
                                    write_execution_log(
                                        &execution_id_for_output,
                                        &format!(
                                            "cleanup-contract-progress-rejected error={error}"
                                        ),
                                    );
                                }
                                emit_event(
                                    &app_for_output,
                                    "task-progress",
                                    &task_id_for_output,
                                    &execution_id_for_output,
                                    &format!("Passo {current}/{total} · {friendly}"),
                                    true,
                                    Some(&format!("{percent}%")),
                                    &task_risk_for_output,
                                );
                            }
                        }
                    }
                }
            } else if tool_progress_active {
                if let Some(value) = cleanup_progress::parse_tool_progress_percent(trimmed) {
                    let rounded = value.round() as u32;
                    if rounded >= tool_percent {
                        tool_percent = rounded;
                        if let Some((current, total)) = cleanup_step {
                            let overall =
                                cleanup_progress::cleanup_progress_percent(current, total, value)
                                    .max(last_cleanup_percent);
                            last_cleanup_percent = overall;

                            if let Err(error) = record_cleanup_progress(
                                &cleanup_lifecycle,
                                operation_contracts::CleanupProgress {
                                    current: Some(current),
                                    total: Some(total),
                                    percent: Some(overall.min(100) as u8),
                                    stage: dism_stage_label.clone(),
                                    message: format!(
                                        "Passo {current}/{total} · {} ({rounded}%)",
                                        dism_stage_label.trim_end_matches('.')
                                    ),
                                },
                            ) {
                                write_execution_log(
                                    &execution_id_for_output,
                                    &format!("cleanup-contract-progress-rejected error={error}"),
                                );
                            }

                            emit_event(
                                &app_for_output,
                                "task-progress",
                                &task_id_for_output,
                                &execution_id_for_output,
                                &format!(
                                    "Passo {current}/{total} · {} ({rounded}%)",
                                    dism_stage_label.trim_end_matches('.')
                                ),
                                true,
                                Some(&format!("{overall}%")),
                                &task_risk_for_output,
                            );
                        }
                    }
                }
            }

            emit_event(
                &app_for_output,
                "task-output",
                &task_id_for_output,
                &execution_id_for_output,
                line,
                true,
                Some("running"),
                &task_risk_for_output,
            );
        };
        let execution_id_for_cancel = execution_id_for_spawn.clone();
        let is_cancelled = move || {
            safety_state()
                .lock()
                .unwrap()
                .is_cancelled(&execution_id_for_cancel)
        };
        let mut registry_change = None;
        let mut apply_registry = |registry_task_id: &str| {
            if task_for_spawn.executor != task_registry::ExecutorType::Registry {
                return Ok(0);
            }
            match apply_registry_task(
                registry_task_id,
                &execution_id_for_spawn,
                snapshot_location.as_deref().unwrap_or_default(),
            ) {
                Ok(change) => {
                    registry_change = Some(change);
                    let count = if matches!(
                        registry_task_id,
                        "limpeza_leve" | "limpeza_media" | "limpeza_pesada"
                    ) {
                        count_mru_registry_keys(snapshot_location.as_deref().unwrap_or_default())
                    } else {
                        0
                    };
                    Ok(count)
                }
                Err(error) => {
                    write_execution_log(
                        &execution_id_for_spawn,
                        &format!("registry-operation-failed error={error}"),
                    );
                    Err(error)
                }
            }
        };

        let execution_started = Instant::now();
        let execution = execute_task(
            &task_for_spawn,
            &execution_id_for_spawn,
            &mut on_output,
            &is_cancelled,
            &mut apply_registry,
            reset_base_authorized,
        );
        drop(apply_registry);
        drop(on_output);
        match execution {
            Ok(output) => {
                let (files_removed, bytes_freed, registry_entries_removed, failures) =
                    parse_cleanup_metrics(&output);
                let elapsed = execution_started.elapsed();
                let elapsed_seconds = elapsed.as_secs();
                let elapsed_label = if elapsed_seconds >= 60 {
                    format!("{} min {} s", elapsed_seconds / 60, elapsed_seconds % 60)
                } else {
                    format!("{:.1} s", elapsed.as_secs_f64())
                };
                let summary = format_cleanup_summary(
                    files_removed,
                    bytes_freed,
                    registry_entries_removed,
                    failures,
                    &elapsed_label,
                );
                let terminal_state = operation_contracts::cleanup_result_state(failures);
                let terminal_label = if failures == 0 {
                    "Concluída"
                } else {
                    "Concluída parcialmente"
                };
                let result_status = if failures == 0 {
                    "completed"
                } else {
                    "partial"
                };
                let cleaned_output = clean_final_cleanup_output(&output);
                let output = if cleaned_output.trim().is_empty() {
                    summary.clone()
                } else {
                    format!("{cleaned_output}\n\n{summary}")
                };
                if let Err(error) = record_cleanup_progress(
                    &cleanup_lifecycle,
                    operation_contracts::CleanupProgress {
                        current: None,
                        total: None,
                        percent: Some(100),
                        stage: terminal_label.into(),
                        message: summary.clone(),
                    },
                ) {
                    write_execution_log(
                        &execution_id_for_spawn,
                        &format!("cleanup-contract-progress-rejected error={error}"),
                    );
                }
                write_execution_log(
                    &execution_id_for_spawn,
                    &format!("task-executor-completed {summary}"),
                );
                let journal_result = if let Some(change) = registry_change.take() {
                    safety_state()
                        .lock()
                        .unwrap()
                        .update_change_result(&change.id, result_status)
                        .map_err(|error| error)
                } else {
                    safety_state()
                        .lock()
                        .unwrap()
                        .record_change(
                            &execution_id_for_spawn,
                            &task_id_for_spawn,
                            &task_name,
                            task.reversible,
                            snapshot_location.as_deref(),
                            result_status,
                        )
                        .map(|_| ())
                        .map_err(|error| error.error)
                };
                if let Err(error) = journal_result {
                    let message = format!(
                        "Tarefa executada, mas não foi possível registrar a alteração no journal: {}",
                        error
                    );
                    write_execution_log(&execution_id_for_spawn, &message);
                    safety_state()
                        .lock()
                        .unwrap()
                        .finish_execution(&execution_id_for_spawn, "journal_failed");
                    if let Err(error) = finish_cleanup_lifecycle(
                        &cleanup_lifecycle,
                        operation_contracts::CleanupExecutionState::Failed,
                        message.clone(),
                        None,
                    ) {
                        write_execution_log(
                            &execution_id_for_spawn,
                            &format!("cleanup-contract-finalization-failed error={error}"),
                        );
                    }
                    emit_event(
                        &app_for_spawn,
                        "task-error",
                        &task_id_for_spawn,
                        &execution_id_for_spawn,
                        &message,
                        false,
                        None,
                        &task_risk_for_spawn,
                    );
                    return;
                }

                if let Err(error) = finish_cleanup_lifecycle(
                    &cleanup_lifecycle,
                    terminal_state,
                    summary.clone(),
                    None,
                ) {
                    write_execution_log(
                        &execution_id_for_spawn,
                        &format!("cleanup-contract-finalization-failed error={error}"),
                    );
                }
                safety_state()
                    .lock()
                    .unwrap()
                    .finish_execution(&execution_id_for_spawn, result_status);
                emit_event(
                    &app_for_spawn,
                    "task-progress",
                    &task_id_for_spawn,
                    &execution_id_for_spawn,
                    "Etapas concluídas.",
                    true,
                    Some("100%"),
                    &task_risk_for_spawn,
                );
                emit_event(
                    &app_for_spawn,
                    "task-output",
                    &task_id_for_spawn,
                    &execution_id_for_spawn,
                    &output,
                    true,
                    Some("100%"),
                    &task_risk_for_spawn,
                );
                emit_event(
                    &app_for_spawn,
                    "task-completed",
                    &task_id_for_spawn,
                    &execution_id_for_spawn,
                    &if failures == 0 {
                        format!("Prontinho! Tarefa concluída: {}", task_name)
                    } else {
                        format!(
                            "Tarefa concluída parcialmente: {}. {} erro(s) registrado(s).",
                            task_name, failures
                        )
                    },
                    true,
                    Some("100%"),
                    &task_risk_for_spawn,
                );

                if should_schedule_shutdown(
                    SHUTDOWN_ON_COMPLETE.load(Ordering::Relaxed),
                    result_status,
                ) {
                    match schedule_shutdown() {
                        Ok(()) => emit_event(
                            &app_for_spawn,
                            "shutdown-scheduled",
                            &task_id_for_spawn,
                            &execution_id_for_spawn,
                            "Desligamento agendado para daqui a 30 segundos.",
                            true,
                            Some("100%"),
                            &task_risk_for_spawn,
                        ),
                        Err(error) => emit_event(
                            &app_for_spawn,
                            "shutdown-error",
                            &task_id_for_spawn,
                            &execution_id_for_spawn,
                            &error,
                            false,
                            None,
                            &task_risk_for_spawn,
                        ),
                    }
                }
            }
            Err(err) => {
                let (files_removed, bytes_freed, registry_entries_removed, _failures) =
                    parse_cleanup_metrics(&streamed_output);
                let elapsed = execution_started.elapsed();
                let elapsed_seconds = elapsed.as_secs();
                let elapsed_label = if elapsed_seconds >= 60 {
                    format!("{} min {} s", elapsed_seconds / 60, elapsed_seconds % 60)
                } else {
                    format!("{:.1} s", elapsed.as_secs_f64())
                };
                let summary = format!(
                    "A tarefa parou antes do fim — {files_removed} arquivos removidos, {registry_entries_removed} chaves/entradas de Registro excluídas, {:.3} GB liberados (estimativa pelos arquivos removidos), tempo até a interrupção/falha: {elapsed_label}.", 
                    bytes_freed as f64 / 1_000_000_000.0
                );
                emit_event(
                    &app_for_spawn,
                    "task-output",
                    &task_id_for_spawn,
                    &execution_id_for_spawn,
                    &summary,
                    true,
                    None,
                    &task_risk_for_spawn,
                );
                write_execution_log(
                    &execution_id_for_spawn,
                    &format!("task-executor-failed error={err}; {summary}"),
                );
                let cancelled = safety_state()
                    .lock()
                    .unwrap()
                    .is_cancelled(&execution_id_for_spawn);
                if cancelled && !err.starts_with("Cancelamento não confirmado") {
                    let mut cancellation_message = err.clone();
                    let rollback_result = if let Some(change) = registry_change.take() {
                        Some(safety_state().lock().unwrap().rollback_task(&change.id))
                    } else if task_for_spawn.reversible && task_for_spawn.rollback_on_failure {
                        let recorded = safety_state().lock().unwrap().record_change(
                            &execution_id_for_spawn,
                            &task_id_for_spawn,
                            &task_name,
                            true,
                            snapshot_location.as_deref(),
                            "cancelled_pending_rollback",
                        );
                        Some(match recorded {
                            Ok(change) => safety_state().lock().unwrap().rollback_task(&change.id),
                            Err(record_error) => safety_state()
                                .lock()
                                .unwrap()
                                .rollback_unrecorded_change(&record_error.change),
                        })
                    } else {
                        None
                    };
                    if let Some(result) = rollback_result {
                        match result {
                            Ok(message) => cancellation_message.push_str(&format!(
                                "\nAs alterações parciais foram revertidas: {message}"
                            )),
                            Err(rollback_error) => cancellation_message.push_str(&format!(
                                "\nAtenção: não foi possível confirmar a reversão de todas as alterações: {rollback_error}"
                            )),
                        }
                    }
                    safety_state()
                        .lock()
                        .unwrap()
                        .finish_execution(&execution_id_for_spawn, "cancelled");
                    if let Err(error) = transition_cleanup_lifecycle(
                        &cleanup_lifecycle,
                        operation_contracts::CleanupExecutionState::Cancelling,
                    ) {
                        write_execution_log(
                            &execution_id_for_spawn,
                            &format!(
                                "cleanup-contract-cancellation-transition-failed error={error}"
                            ),
                        );
                    }
                    if let Err(error) = finish_cleanup_lifecycle(
                        &cleanup_lifecycle,
                        operation_contracts::CleanupExecutionState::Cancelled,
                        cancellation_message.clone(),
                        None,
                    ) {
                        write_execution_log(
                            &execution_id_for_spawn,
                            &format!("cleanup-contract-finalization-failed error={error}"),
                        );
                    }
                    emit_event(
                        &app_for_spawn,
                        "task-cancelled",
                        &task_id_for_spawn,
                        &execution_id_for_spawn,
                        &cancellation_message,
                        false,
                        None,
                        &task_risk_for_spawn,
                    );
                } else {
                    let failed_change_result = if let Some(change) = registry_change.take() {
                        Ok(change)
                    } else {
                        safety_state().lock().unwrap().record_change(
                            &execution_id_for_spawn,
                            &task_id_for_spawn,
                            &task_name,
                            task.reversible,
                            snapshot_location.as_deref(),
                            "failed",
                        )
                    };
                    let failed_change = match failed_change_result {
                        Ok(change) => change,
                        Err(record_error) => {
                            let rollback_result = if task.rollback_on_failure && task.reversible {
                                Some(
                                    safety_state()
                                        .lock()
                                        .unwrap()
                                        .rollback_unrecorded_change(&record_error.change),
                                )
                            } else {
                                None
                            };
                            let final_status = match rollback_result.as_ref() {
                                Some(Ok(_)) => "failed_journal_error_and_rolled_back",
                                Some(Err(_)) => "failed_journal_error_rollback_failed",
                                None => "failed_journal_error",
                            };
                            let mut message = format!(
                                "{err}; não foi possível registrar a alteração no journal: {}",
                                record_error.error
                            );
                            if let Some(Err(rollback_error)) = rollback_result.as_ref() {
                                message.push_str(&format!(
                                    "; rollback também falhou: {rollback_error}"
                                ));
                            }
                            write_execution_log(&execution_id_for_spawn, &message);
                            safety_state()
                                .lock()
                                .unwrap()
                                .finish_execution(&execution_id_for_spawn, final_status);
                            if let Err(error) = finish_cleanup_lifecycle(
                                &cleanup_lifecycle,
                                operation_contracts::CleanupExecutionState::Failed,
                                message.clone(),
                                None,
                            ) {
                                write_execution_log(
                                    &execution_id_for_spawn,
                                    &format!("cleanup-contract-finalization-failed error={error}"),
                                );
                            }
                            emit_event(
                                &app_for_spawn,
                                "task-error",
                                &task_id_for_spawn,
                                &execution_id_for_spawn,
                                &message,
                                false,
                                None,
                                &task_risk_for_spawn,
                            );
                            return;
                        }
                    };
                    let final_status = if task.rollback_on_failure && task.reversible {
                        let rollback_result = safety_state()
                            .lock()
                            .unwrap()
                            .rollback_task(&failed_change.id);
                        match rollback_result {
                            Ok(_) => "failed_and_rolled_back",
                            Err(_) => match safety_state()
                                .lock()
                                .unwrap()
                                .rollback_status(&failed_change.id)
                            {
                                Some(safety::RollbackStatus::RollbackPartial) => {
                                    "failed_rollback_partial"
                                }
                                _ => "failed_rollback_error",
                            },
                        }
                    } else {
                        "failed"
                    };
                    if let Err(persist_error) = safety_state()
                        .lock()
                        .unwrap()
                        .update_change_result(&failed_change.id, final_status)
                    {
                        write_execution_log(
                            &execution_id_for_spawn,
                            &format!("journal update failed after task error: {persist_error}"),
                        );
                    }
                    safety_state()
                        .lock()
                        .unwrap()
                        .finish_execution(&execution_id_for_spawn, final_status);
                    let terminal_state =
                        if files_removed > 0 || bytes_freed > 0 || registry_entries_removed > 0 {
                            operation_contracts::CleanupExecutionState::PartiallyCompleted
                        } else {
                            operation_contracts::CleanupExecutionState::Failed
                        };
                    if let Err(error) = finish_cleanup_lifecycle(
                        &cleanup_lifecycle,
                        terminal_state,
                        err.clone(),
                        None,
                    ) {
                        write_execution_log(
                            &execution_id_for_spawn,
                            &format!("cleanup-contract-finalization-failed error={error}"),
                        );
                    }
                    emit_event(
                        &app_for_spawn,
                        "task-error",
                        &task_id_for_spawn,
                        &execution_id_for_spawn,
                        &format!("{err} ({final_status})"),
                        false,
                        None,
                        &task_risk_for_spawn,
                    );
                }
            }
        }
    });
    Ok(execution)
}

#[tauri::command]
async fn get_running_browsers() -> Result<Vec<String>, String> {
    #[cfg(target_os = "windows")]
    {
        let mut command = Command::new("powershell");
        configure_hidden_console(&mut command);
        let output = command
            .args(["-NoProfile", "-NonInteractive", "-Command",
                "$names=@('chrome','msedge','brave','vivaldi','opera','firefox'); $found=@(Get-Process -Name $names -ErrorAction SilentlyContinue | Select-Object -ExpandProperty ProcessName -Unique); ConvertTo-Json -InputObject @($found) -Compress"])
            .output()
            .map_err(|error| format!("Não foi possível verificar os navegadores abertos: {error}"))?;
        if !output.status.success() {
            return Err("Não foi possível verificar os navegadores abertos.".to_string());
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let value: serde_json::Value = serde_json::from_str(text.trim())
            .map_err(|error| format!("Resposta inválida ao verificar navegadores: {error}"))?;
        let values = value.as_array().cloned().unwrap_or_else(|| vec![value]);
        return Ok(values
            .into_iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect());
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(Vec::new())
    }
}

#[tauri::command]
async fn prepare_browser_cleanup(close_running: bool) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        if close_running {
            let mut command = Command::new("powershell");
            configure_hidden_console(&mut command);
            let output = command
                .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command",
                    "$names=@('chrome','msedge','brave','vivaldi','opera','firefox'); Get-Process -Name $names -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue; 'Navegadores encerrados quando estavam em execução.'"])
                .output()
                .map_err(|error| format!("Não foi possível fechar os navegadores: {error}"))?;
            if !output.status.success() {
                return Err("Não foi possível fechar os navegadores. Feche-os manualmente ou escolha ignorar a limpeza dos navegadores.".to_string());
            }
            BROWSER_CLEANUP_ENABLED.store(true, Ordering::Relaxed);
            return Ok("A limpeza dos caches dos navegadores está habilitada.".to_string());
        }
        BROWSER_CLEANUP_ENABLED.store(false, Ordering::Relaxed);
        return Ok("A limpeza dos caches dos navegadores será ignorada.".to_string());
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = close_running;
        Ok("A limpeza de navegadores só está disponível no Windows.".to_string())
    }
}

fn validate_execution_task(
    safety: &SafetyManager,
    task_id: &str,
    execution_id: &str,
) -> Result<(), String> {
    let execution = safety
        .execution_state
        .get(execution_id)
        .ok_or_else(|| "A execução informada não existe mais.".to_string())?;
    if execution.task_id != task_id {
        return Err("A execução informada não pertence à tarefa solicitada.".to_string());
    }
    if execution.status != "running" && execution.status != "cancelling" {
        return Err("A tarefa não está mais em execução.".to_string());
    }
    Ok(())
}

#[tauri::command]
async fn cancel_task(task_id: String, execution_id: Option<String>) -> Result<String, String> {
    let mut safety = safety_state().lock().unwrap();
    let execution_id = execution_id
        .or_else(|| safety.execution_for_task(&task_id))
        .ok_or_else(|| {
            format!("Identificador da execução obrigatório ou ambíguo para a tarefa: {task_id}")
        })?;
    validate_execution_task(&safety, &task_id, &execution_id)?;
    if safety.cancel_execution(&execution_id) {
        Ok(format!(
            "Tarefa marcada para cancelamento: {task_id} ({execution_id})"
        ))
    } else {
        Err(format!("A tarefa não está mais em execução: {task_id}"))
    }
}

#[tauri::command]
async fn get_debloat_profile_tasks(
    profile: task_registry::TweakProfile,
    selected_ids: Vec<String>,
) -> Result<Vec<String>, String> {
    let registry = TaskRegistry::try_new()?;
    tweak_profiles::resolve_task_ids(&registry, profile, &selected_ids)
}

#[tauri::command]
async fn create_restore_point() -> Result<String, String> {
    let mut safety = safety_state().lock().unwrap();
    safety.create_restore_point("Qboa Digital — Proteção do sistema")
}

#[tauri::command]
async fn rollback_session() -> Result<Vec<String>, String> {
    let mut safety = safety_state().lock().unwrap();
    safety.rollback_session(None)
}

#[tauri::command]
async fn get_session_history() -> Result<Vec<safety::ChangeRecord>, String> {
    Ok(safety_state().lock().unwrap().journal())
}

#[tauri::command]
async fn run_diagnostic_check(
    app: AppHandle,
    mode: diagnostics::DiagnosticMode,
) -> Result<diagnostics_store::StoredDiagnosticReport, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Não foi possível localizar a pasta de dados do QBoa: {error}"))?;
    let mut stored = diagnostics_store::StoredDiagnosticReport::new(mode);
    diagnostics_store::save(&app_data_dir, &stored)?;
    let started = Instant::now();
    let mut backend = diagnostics::WindowsDiagnosticBackend::default();
    let execution = diagnostics::run_with_checkpoint(&mut backend, mode, |snapshot| {
        stored.checkpoint(snapshot.clone());
        diagnostics_store::save(&app_data_dir, &stored)
    });
    match execution {
        Ok(report) => stored.apply_result(report, started.elapsed().as_millis() as u64),
        Err(error) => stored.fail(error, started.elapsed().as_millis() as u64),
    }
    diagnostics_store::save(&app_data_dir, &stored)?;
    Ok(stored)
}

#[tauri::command]
async fn get_diagnostic_reports(
    app: AppHandle,
) -> Result<Vec<diagnostics_store::StoredDiagnosticReport>, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Não foi possível localizar a pasta de dados do QBoa: {error}"))?;
    diagnostics_store::load_all(&app_data_dir)
}

#[cfg(target_os = "windows")]
fn execute_storage_script(
    mode: &str,
    disk_id: Option<&str>,
    app: Option<&AppHandle>,
) -> Result<serde_json::Value, String> {
    if !matches!(mode, "list" | "test") {
        return Err("Modo de teste de armazenamento inválido.".into());
    }
    if let Some(id) = disk_id {
        if !id.split_once(':').is_some_and(|(number, letter)| {
            !number.is_empty()
                && number.bytes().all(|byte| byte.is_ascii_digit())
                && letter.len() == 1
                && letter.as_bytes()[0].is_ascii_uppercase()
        }) {
            return Err("Identificador de disco inválido.".into());
        }
    }

    let disk_id = disk_id.unwrap_or("");
    let counter = STORAGE_SCRIPT_COUNTER.fetch_add(1, Ordering::Relaxed);
    let script_path = std::env::temp_dir().join(format!(
        "qboa-storage-{}-{counter:016x}.ps1",
        std::process::id()
    ));
    let mut created_script = false;
    let execution = (|| -> Result<(std::process::ExitStatus, String, String), String> {
        let mut script_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&script_path)
            .map_err(|error| {
                format!("Não foi possível criar o script temporário de armazenamento: {error}")
            })?;
        created_script = true;
        script_file
            .write_all(include_str!("../scripts/storage_diagnostic.ps1").as_bytes())
            .map_err(|error| {
                format!("Não foi possível gravar o script temporário de armazenamento: {error}")
            })?;
        drop(script_file);

        let mut command = Command::new("powershell.exe");
        configure_hidden_console(&mut command);
        command
            .env("QBOA_STORAGE_MODE", mode)
            .env("QBOA_STORAGE_DISK_ID", disk_id)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&script_path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = command.spawn().map_err(|error| {
            format!("Não foi possível iniciar o coletor de armazenamento: {error}")
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            "Não foi possível acompanhar a saída do coletor de armazenamento.".to_string()
        })?;
        let stderr = child.stderr.take().ok_or_else(|| {
            "Não foi possível acompanhar os erros do coletor de armazenamento.".to_string()
        })?;
        let stderr_reader = std::thread::spawn(move || {
            let mut content = String::new();
            let mut reader = BufReader::new(stderr);
            let _ = reader.read_to_string(&mut content);
            content
        });

        let mut stdout_reader = BufReader::new(stdout);
        let mut stdout_content = String::new();
        let mut line = String::new();
        loop {
            line.clear();
            let bytes_read = stdout_reader.read_line(&mut line).map_err(|error| {
                format!("Falha ao ler a saída do coletor de armazenamento: {error}")
            })?;
            if bytes_read == 0 {
                break;
            }
            if let Some(sample) = line
                .trim_end_matches(|character| character == '\r' || character == '\n')
                .strip_prefix("QBOA_PROGRESS|")
            {
                if let Some(app) = app {
                    let fields: Vec<&str> = sample.split('|').collect();
                    if fields.len() == 6 {
                        let parsed = (
                            fields[1].parse::<u64>(),
                            fields[2].parse::<u64>(),
                            fields[3].parse::<u64>(),
                            fields[4].parse::<f64>(),
                            fields[5].parse::<f64>(),
                        );
                        if let (
                            Ok(elapsed_ms),
                            Ok(bytes_transferred),
                            Ok(operations),
                            Ok(mb_per_second),
                            Ok(iops),
                        ) = parsed
                        {
                            if mb_per_second.is_finite() && iops.is_finite() {
                                let _ = app.emit(
                                    "qboa-storage-benchmark-progress",
                                    serde_json::json!({
                                        "disk_id": disk_id,
                                        "kind": fields[0],
                                        "elapsed_ms": elapsed_ms,
                                        "bytes_transferred": bytes_transferred,
                                        "operations": operations,
                                        "mb_per_second": mb_per_second,
                                        "iops": iops
                                    }),
                                );
                            }
                        }
                    }
                }
            } else {
                stdout_content.push_str(&line);
            }
        }
        let status = child.wait().map_err(|error| {
            format!("Não foi possível aguardar o coletor de armazenamento: {error}")
        })?;
        let stderr_content = stderr_reader
            .join()
            .unwrap_or_else(|_| "Falha ao recuperar a saída de erro do coletor.".to_string());
        Ok((status, stdout_content, stderr_content))
    })();
    if created_script {
        std::fs::remove_file(&script_path).map_err(|error| {
            format!("Não foi possível remover o script temporário de armazenamento: {error}")
        })?;
    }
    let (status, stdout, stderr) = execution?;
    if !status.success() {
        let stderr = decode_process_output(stderr.as_bytes());
        let stdout = decode_process_output(stdout.as_bytes());
        let details = if !stderr.trim().is_empty() {
            stderr
        } else {
            stdout
        };
        return Err(format!(
            "O coletor de armazenamento falhou: {}",
            details.trim()
        ));
    }
    serde_json::from_str::<serde_json::Value>(&stdout)
        .map_err(|error| format!("O coletor de armazenamento retornou JSON inválido: {error}"))
}

#[cfg(not(target_os = "windows"))]
fn execute_storage_script(
    mode: &str,
    disk_id: Option<&str>,
    _app: Option<&AppHandle>,
) -> Result<serde_json::Value, String> {
    use serde_json::json;

    if mode == "list" {
        return Ok(json!([{
            "id": "0:C",
            "disk_number": 0,
            "model": "Disco fictício para testes de interface",
            "capacity_bytes": 256000000000u64,
            "volume_capacity_bytes": 256000000000u64,
            "volume": "C:\\",
            "free_bytes": 128000000000u64,
            "class": "nvme",
            "bus_type": "NVMe",
            "backend": "fake"
        }]));
    }
    if mode != "test" || disk_id != Some("0:C") {
        return Err("Identificador de disco inválido para o backend fictício.".into());
    }
    Ok(json!({
        "disk_id": "0:C",
        "disk_name": "Disco fictício para testes de interface",
        "volume": "C:\\",
        "capacity_bytes": 256000000000u64,
        "volume_capacity_bytes": 256000000000u64,
        "free_bytes": 128000000000u64,
        "class": "nvme",
        "bus_type": "NVMe",
        "backend": "fake",
        "measurements": [
            {"kind":"seq_small_write","value":123.0,"unit":"MB/s","bytes_transferred":10485760,"duration_ms":100.0,"queue_depth":1,"block_size_bytes":131072,"reason":null},
            {"kind":"seq_small_read","value":130.0,"unit":"MB/s","bytes_transferred":10485760,"duration_ms":100.0,"queue_depth":1,"block_size_bytes":131072,"reason":null},
            {"kind":"seq_large_write","value":1700.0,"unit":"MB/s","bytes_transferred":134217728,"duration_ms":100.0,"queue_depth":8,"block_size_bytes":1048576,"reason":null},
            {"kind":"seq_large_read","value":2100.0,"unit":"MB/s","bytes_transferred":134217728,"duration_ms":100.0,"queue_depth":8,"block_size_bytes":1048576,"reason":null},
            {"kind":"random_small_write","value":12000.0,"unit":"IOPS","bytes_transferred":10485760,"duration_ms":100.0,"queue_depth":1,"block_size_bytes":4096,"reason":null},
            {"kind":"random_small_read","value":16000.0,"unit":"IOPS","bytes_transferred":10485760,"duration_ms":100.0,"queue_depth":1,"block_size_bytes":4096,"reason":null},
            {"kind":"random_large_write","value":80000.0,"unit":"IOPS","bytes_transferred":134217728,"duration_ms":100.0,"queue_depth":32,"block_size_bytes":4096,"reason":null},
            {"kind":"random_large_read","value":95000.0,"unit":"IOPS","bytes_transferred":134217728,"duration_ms":100.0,"queue_depth":32,"block_size_bytes":4096,"reason":null}
        ],
        "smart": {
            "usable": true,
            "source": "backend fictício (sem hardware real)",
            "predicted_failure": false,
            "reallocated": 0,
            "pending": 0,
            "uncorrectable": 0,
            "interface_crc_before": 0,
            "interface_crc_after": 0,
            "wear_percent": 4.0,
            "wear_limit_percent": 100.0,
            "temperature_c": 36.0,
            "pio_mode": false,
            "slow_sata_link": false,
            "usb_slow": false,
            "attributes": [],
            "reliability_metrics": []
        },
        "recommendation": "inconclusivo",
        "reasons": [],
        "execution_status": "simulated",
        "space_available": true,
        "issues": ["Dados simulados para desenvolvimento; nenhuma leitura ou medição de hardware foi executada."]
    }))
}

#[tauri::command]
fn list_storage_disks() -> Result<serde_json::Value, String> {
    execute_storage_script("list", None, None)
}

#[tauri::command]
async fn run_storage_diagnostic(
    app: AppHandle,
    disk_id: String,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
    let _start_guard = operation_start_gate()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if gpu_diagnostic::is_active() {
        return Err(
            "O teste de GPU está em andamento. Aguarde ou cancele antes de testar o armazenamento."
                .into(),
        );
    }
    if cpu_diagnostic::is_active() {
        return Err(
            "O diagnóstico de CPU está em andamento. Aguarde ou cancele o teste antes de testar o armazenamento."
                .to_string(),
        );
    }
    if memory_test::session::is_active() {
        return Err(
            "O teste de RAM está em andamento. Aguarde ou cancele a sessão antes de testar o armazenamento."
                .to_string(),
        );
    }
    let started_at = storage_diagnostic::timestamp_now();
    let mut result = execute_storage_script("test", Some(&disk_id), Some(&app))?;
    let mut report: storage_diagnostic::StorageReport = serde_json::from_value(result.clone())
        .map_err(|error| format!("Relatório de armazenamento incompleto: {error}"))?;
    storage_diagnostic::evaluate(&mut report);
    let object = result
        .as_object_mut()
        .ok_or_else(|| "Relatório de armazenamento não é um objeto JSON.".to_string())?;
    object.insert(
        "recommendation".into(),
        serde_json::to_value(report.recommendation)
            .map_err(|error| format!("Falha ao serializar estado interno: {error}"))?,
    );
    object.insert(
        "reasons".into(),
        serde_json::to_value(report.reasons)
            .map_err(|error| format!("Falha ao serializar evidências: {error}"))?,
    );
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Não foi possível localizar a pasta de dados do QBoa: {error}"))?;
    storage_diagnostic::persist_report(&app_data_dir, &mut result, started_at)?;
    Ok(result)

    })
    .await
    .map_err(|error| format!("A tarefa de armazenamento foi interrompida: {error}"))?
}

#[tauri::command]
fn get_storage_diagnostic_reports(app: AppHandle) -> Result<serde_json::Value, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Não foi possível localizar a pasta de dados do QBoa: {error}"))?;
    storage_diagnostic::load_stored_reports(&app_data_dir)
}

#[tauri::command]
async fn start_memory_test(
    app: AppHandle,
    profile: memory_test::runner::MemoryTestProfile,
    memory_budget_bytes: Option<u64>,
    preferred_block_bytes: Option<usize>,
    seed: Option<u64>,
) -> Result<memory_test::session::MemoryTestSessionSnapshot, String> {
    let _start_guard = operation_start_gate()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if safety_state().lock().unwrap().is_task_running() {
        return Err("Já existe uma tarefa do QBoa em andamento. Aguarde sua conclusão antes de testar a RAM.".to_string());
    }
    if gpu_diagnostic::is_active() {
        return Err(
            "O teste de GPU está em andamento. Aguarde ou cancele antes de iniciar o teste de RAM."
                .into(),
        );
    }
    if cpu_diagnostic::is_active() {
        return Err(
            "O teste de CPU está em andamento. Aguarde ou cancele antes de iniciar o teste de RAM."
                .to_string(),
        );
    }
    let mut config = memory_test::runner::MemoryTestConfig::for_profile(profile);
    if let Some(value) = memory_budget_bytes {
        config.memory_budget_bytes = value;
    }
    if let Some(value) = preferred_block_bytes {
        config.preferred_block_bytes = value;
    }
    if let Some(value) = seed {
        config.seed = value;
    }
    if profile == memory_test::runner::MemoryTestProfile::Custom {
        let total_physical_bytes = memory_inventory::collect()?.total_physical_bytes;
        if config.memory_budget_bytes > total_physical_bytes {
            return Err(
                "O orçamento personalizado não pode superar o total de RAM física detectada."
                    .to_string(),
            );
        }
    }
    memory_test::session::start(app, config)
}

#[tauri::command]
fn get_memory_diagnostic_reports(app: AppHandle) -> Result<Vec<serde_json::Value>, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Não foi possível localizar a pasta de dados do QBoa: {error}"))?;
    memory_test::reports::load_reports(&app_data_dir)
}

#[tauri::command]
fn get_memory_test_session() -> Option<memory_test::session::MemoryTestSessionSnapshot> {
    memory_test::session::get_session()
}

#[tauri::command]
fn cancel_memory_test(
    app: AppHandle,
    session_id: Option<String>,
) -> Result<memory_test::session::MemoryTestSessionSnapshot, String> {
    memory_test::session::cancel(&app, session_id.as_deref())
}

#[tauri::command]
async fn get_memory_inventory() -> Result<memory_inventory::MemoryInventory, String> {
    memory_inventory::collect()
}

#[tauri::command]
async fn get_cpu_inventory(app: AppHandle) -> Result<cpu_diagnostic::CpuInventory, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Não foi possível localizar a pasta de dados do QBoa: {error}"))?;
    cpu_diagnostic::collect_inventory(&app_data_dir)
}

#[tauri::command]
fn install_pawnio(app: AppHandle) -> Result<String, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Não foi possível localizar a pasta de dados do QBoa: {error}"))?;
    cpu_diagnostic::install_pawnio(&app_data_dir)
}

#[tauri::command]
fn start_cpu_test(
    app: AppHandle,
    profile: cpu_diagnostic::CpuTestProfile,
) -> Result<cpu_diagnostic::CpuTestSessionSnapshot, String> {
    let _start_guard = operation_start_gate()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if safety_state().lock().unwrap().is_task_running() {
        return Err(
            "Há uma tarefa de limpeza/manutenção em andamento. Aguarde sua conclusão antes de iniciar um teste de CPU."
                .to_string(),
        );
    }
    if gpu_diagnostic::is_active() {
        return Err(
            "O teste de GPU está em andamento. Aguarde ou cancele antes de iniciar o teste de CPU."
                .into(),
        );
    }
    if memory_test::session::is_active() {
        return Err(
            "O teste de RAM está em andamento. Aguarde ou cancele antes de iniciar o teste de CPU."
                .to_string(),
        );
    }
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Não foi possível localizar a pasta de dados do QBoa: {error}"))?;
    let inventory = cpu_diagnostic::collect_inventory(&app_data_dir)?;
    if !inventory.sensor_available {
        return Err(inventory.sensor_note);
    }
    cpu_diagnostic::start(app, app_data_dir, profile, inventory)
}

#[tauri::command]
fn get_cpu_test_session() -> Option<cpu_diagnostic::CpuTestSessionSnapshot> {
    cpu_diagnostic::get_session()
}

#[tauri::command]
fn cancel_cpu_test(
    app: AppHandle,
    session_id: Option<String>,
) -> Result<cpu_diagnostic::CpuTestSessionSnapshot, String> {
    cpu_diagnostic::cancel(&app, session_id.as_deref())
}

#[tauri::command]
fn get_cpu_diagnostic_reports(
    app: AppHandle,
) -> Result<Vec<cpu_diagnostic::CpuTestReport>, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Não foi possível localizar a pasta de dados do QBoa: {error}"))?;
    cpu_diagnostic::load_reports(&app_data_dir)
}

#[tauri::command]
fn get_gpu_inventory(app: AppHandle) -> Result<gpu_diagnostic::GpuInventory, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Não foi possível localizar a pasta de dados do QBoa: {error}"))?;
    gpu_diagnostic::collect_inventory(&app_data_dir)
}

#[tauri::command]
fn start_gpu_test(
    app: AppHandle,
    profile: gpu_diagnostic::GpuTestProfile,
) -> Result<gpu_diagnostic::GpuTestSessionSnapshot, String> {
    let _start_guard = operation_start_gate()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if safety_state().lock().unwrap().is_task_running() {
        return Err("Há uma tarefa de limpeza/manutenção em andamento. Aguarde sua conclusão antes de iniciar o teste de GPU.".into());
    }
    if memory_test::session::is_active() || cpu_diagnostic::is_active() {
        return Err("Outro teste de hardware está em andamento. Aguarde ou cancele a sessão atual antes de iniciar o teste de GPU.".into());
    }
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Não foi possível localizar a pasta de dados do QBoa: {error}"))?;
    let inventory = gpu_diagnostic::collect_inventory(&app_data_dir)?;
    if !inventory.sensor_available {
        return Err(inventory.sensor_note);
    }
    gpu_diagnostic::start(app, app_data_dir, profile, inventory)
}

#[tauri::command]
fn get_gpu_test_session() -> Option<gpu_diagnostic::GpuTestSessionSnapshot> {
    gpu_diagnostic::get_session()
}

#[tauri::command]
fn cancel_gpu_test(
    app: AppHandle,
    session_id: Option<String>,
) -> Result<gpu_diagnostic::GpuTestSessionSnapshot, String> {
    gpu_diagnostic::cancel(&app, session_id.as_deref())
}

#[tauri::command]
fn get_gpu_diagnostic_reports(
    app: AppHandle,
) -> Result<Vec<gpu_diagnostic::GpuTestReport>, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Não foi possível localizar a pasta de dados do QBoa: {error}"))?;
    gpu_diagnostic::load_reports(&app_data_dir)
}

#[tauri::command]
async fn get_capability_inventory() -> Result<capability_inventory::CapabilityInventory, String> {
    capability_inventory::collect()
}

#[derive(Clone, Serialize)]
struct TechnicalInventorySystemSnapshot {
    system: technical_inventory::CategoryCollection<technical_inventory::SystemCategory>,
    machine: technical_inventory::MachineIdentity,
}

#[tauri::command]
fn get_technical_inventory_system_snapshot() -> Result<TechnicalInventorySystemSnapshot, String> {
    let (system, machine) = technical_inventory_collectors::collect_system_category()?;
    Ok(TechnicalInventorySystemSnapshot { system, machine })
}

#[derive(Clone, Serialize)]
struct TechnicalInventoryCpuSnapshot {
    cpu: technical_inventory::CategoryCollection<technical_inventory::CpuCategory>,
}

#[tauri::command]
fn get_technical_inventory_cpu_snapshot() -> Result<TechnicalInventoryCpuSnapshot, String> {
    let cpu = technical_inventory_collectors::collect_cpu_category()?;
    Ok(TechnicalInventoryCpuSnapshot { cpu })
}

#[derive(Clone, Serialize)]
struct TechnicalInventoryMemorySnapshot {
    memory: technical_inventory::CategoryCollection<technical_inventory::MemoryCategory>,
}

#[tauri::command]
fn get_technical_inventory_memory_snapshot() -> Result<TechnicalInventoryMemorySnapshot, String> {
    let memory = technical_inventory_collectors::collect_memory_category()?;
    Ok(TechnicalInventoryMemorySnapshot { memory })
}

#[derive(Clone, Serialize)]
struct TechnicalInventoryFirmwareSnapshot {
    firmware: technical_inventory::CategoryCollection<technical_inventory::FirmwareCategory>,
}

#[tauri::command]
fn get_technical_inventory_firmware_snapshot() -> Result<TechnicalInventoryFirmwareSnapshot, String>
{
    let firmware = technical_inventory_collectors::collect_firmware_category()?;
    Ok(TechnicalInventoryFirmwareSnapshot { firmware })
}

#[derive(Clone, Serialize)]
struct TechnicalInventoryGpuSnapshot {
    gpu: technical_inventory::CategoryCollection<technical_inventory::GpuCategory>,
}

#[tauri::command]
fn get_technical_inventory_gpu_snapshot() -> Result<TechnicalInventoryGpuSnapshot, String> {
    let gpu = technical_inventory_collectors::collect_gpu_category()?;
    Ok(TechnicalInventoryGpuSnapshot { gpu })
}

#[derive(Clone, Serialize)]
struct TechnicalInventoryDisplaySnapshot {
    displays: technical_inventory::CategoryCollection<technical_inventory::DisplayCategory>,
}

#[tauri::command]
fn get_technical_inventory_display_snapshot() -> Result<TechnicalInventoryDisplaySnapshot, String> {
    let displays = technical_inventory_collectors::collect_display_category()?;
    Ok(TechnicalInventoryDisplaySnapshot { displays })
}

#[derive(Clone, Serialize)]
struct TechnicalInventoryAudioSnapshot {
    audio_peripherals:
        technical_inventory::CategoryCollection<technical_inventory::AudioPeripheralCategory>,
}

#[tauri::command]
fn get_technical_inventory_audio_snapshot() -> Result<TechnicalInventoryAudioSnapshot, String> {
    let audio_peripherals = technical_inventory_collectors::collect_audio_category()?;
    Ok(TechnicalInventoryAudioSnapshot { audio_peripherals })
}

#[derive(Clone, Serialize)]
struct TechnicalInventoryAudioEnhancementsSnapshot {
    audio_enhancements:
        technical_inventory::CategoryCollection<technical_inventory::AudioEnhancementsCategory>,
}

#[tauri::command]
fn get_technical_inventory_audio_enhancements_snapshot(
) -> Result<TechnicalInventoryAudioEnhancementsSnapshot, String> {
    let audio_enhancements = technical_inventory_collectors::collect_audio_enhancements_category()?;
    Ok(TechnicalInventoryAudioEnhancementsSnapshot { audio_enhancements })
}

#[derive(Clone, Serialize)]
struct TechnicalInventoryNetworkSnapshot {
    network: technical_inventory::CategoryCollection<technical_inventory::NetworkCategory>,
}

#[tauri::command]
fn get_technical_inventory_network_snapshot() -> Result<TechnicalInventoryNetworkSnapshot, String> {
    let network = technical_inventory_collectors::collect_network_category()?;
    Ok(TechnicalInventoryNetworkSnapshot { network })
}

#[derive(Clone, Serialize)]
struct DefenderDiagnosticSnapshot {
    report: serde_json::Value,
}

#[tauri::command]
async fn get_defender_diagnostic_snapshot() -> Result<DefenderDiagnosticSnapshot, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let script = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$errors = [System.Collections.Generic.List[string]]::new()
$status = $null
$detections = @()
$allDetections = @()
$threats = @()
$services = @()
$detectionsQuerySucceeded = $false
$threatsQuerySucceeded = $false
function Convert-MpDate($value) {
    if ($null -eq $value) { return $null }
    try { return ([datetime]$value).ToUniversalTime().ToString('o') }
    catch { return $null }
}
function Get-ThreatStatusLabel($id) {
    switch ([int]$id) {
        0 { 'Desconhecido' }
        1 { 'Detectada' }
        2 { 'Limpa' }
        3 { 'Em quarentena' }
        4 { 'Removida' }
        5 { 'Permitida' }
        6 { 'Bloqueada' }
        102 { 'Falha ao limpar' }
        103 { 'Falha ao colocar em quarentena' }
        104 { 'Falha ao remover' }
        105 { 'Falha ao permitir' }
        106 { 'Abandonada' }
        107 { 'Falha ao bloquear' }
        default { 'Código não documentado' }
    }
}
function Get-ExecutionStatusLabel($id) {
    switch ([int]$id) {
        0 { 'Desconhecido' }
        1 { 'Bloqueada' }
        2 { 'Permitida' }
        3 { 'Em execução' }
        4 { 'Não está em execução' }
        default { 'Código não documentado' }
    }
}
function Get-DetectionSourceLabel($id) {
    switch ([int]$id) {
        0 { 'Desconhecida' }
        1 { 'Usuário' }
        2 { 'Sistema' }
        3 { 'Proteção em tempo real' }
        4 { 'Inspeção de arquivos baixados' }
        5 { 'Inspeção de rede' }
        7 { 'Early Launch Anti-Malware' }
        8 { 'Atestado local' }
        9 { 'Atestado remoto' }
        default { 'Origem não documentada' }
    }
}
function Get-SeverityLabel($id) {
    switch ([int]$id) {
        0 { 'Desconhecida' }
        1 { 'Baixa' }
        2 { 'Moderada' }
        4 { 'Alta' }
        5 { 'Grave' }
        default { 'Código não documentado' }
    }
}
function Get-ThreatErrorInfo($code) {
    if ($null -eq $code -or [int64]$code -eq 0) { return $null }
    try {
        $unsignedCode = [BitConverter]::ToUInt32([BitConverter]::GetBytes([int32]$code), 0)
        $hexCode = '0x{0:X8}' -f $unsignedCode
    } catch { return $null }
    $info = switch ($hexCode) {
        '0x80508020' { @('Configuração inválida do mecanismo antimalware.', 'O Defender identificou um problema de configuração. Verifique as definições do antivírus e tente novamente.') }
        '0x80508021' { @('O Defender não conseguiu colocar a ameaça em quarentena.', 'Atualize as definições e verifique se o usuário tem permissão para acessar os recursos necessários.') }
        '0x80508022' { @('É necessário reiniciar o Windows para concluir a remoção.', 'Reinicie o computador e confira novamente o histórico de proteção.') }
        '0x80508023' { @('A ameaça não foi encontrada no local esperado.', 'O item pode já ter sido removido ou bloqueado antes da quarentena. Atualize as definições e execute uma nova verificação para confirmar o estado atual.') }
        '0x80508024' { @('O Defender exige uma verificação completa.', 'Execute uma verificação completa do sistema e confira novamente o histórico de proteção.') }
        '0x80508025' { @('A remoção exige etapas manuais.', 'Consulte os detalhes específicos da ameaça no histórico de proteção e siga as instruções de correção indicadas pelo Defender.') }
        '0x80508026' { @('A ação de remoção não é compatível com esse tipo de contêiner.', 'Se a detecção estiver dentro de um arquivo compactado, remova o item do arquivo ou exclua o contêiner conforme necessário.') }
        '0x80508027' { @('A remoção de ameaças de baixa ou média gravidade está desabilitada.', 'Revise a configuração de remediação do Defender e o item detectado.') }
        '0x80508029' { @('É necessária uma nova verificação da ameaça.', 'Atualize as definições e execute uma nova verificação.') }
        default { $null }
    }
    if ($null -eq $info) {
        return [ordered]@{ HexCode = $hexCode; Label = $null; Guidance = $null }
    }
    return [ordered]@{ HexCode = $hexCode; Label = $info[0]; Guidance = $info[1] }
}
try {
    if (-not (Get-Command Get-MpComputerStatus -ErrorAction SilentlyContinue)) {
        throw 'Cmdlet Get-MpComputerStatus indisponível.'
    }
    $raw = Get-MpComputerStatus
    $status = [ordered]@{
        AMServiceEnabled = $raw.AMServiceEnabled
        AntivirusEnabled = $raw.AntivirusEnabled
        AntispywareEnabled = $raw.AntispywareEnabled
        RealTimeProtectionEnabled = $raw.RealTimeProtectionEnabled
        BehaviorMonitorEnabled = $raw.BehaviorMonitorEnabled
        IoavProtectionEnabled = $raw.IoavProtectionEnabled
        NISEnabled = $raw.NISEnabled
        IsTamperProtected = $raw.IsTamperProtected
        AntivirusSignatureVersion = $raw.AntivirusSignatureVersion
        AntivirusSignatureLastUpdated = Convert-MpDate $raw.AntivirusSignatureLastUpdated
        AntivirusEngineVersion = $raw.AntivirusEngineVersion
        AMProductVersion = $raw.AMProductVersion
        QuickScanAge = $raw.QuickScanAge
        FullScanAge = if ([uint64]$raw.FullScanAge -eq 4294967295) { $null } else { $raw.FullScanAge }
        AntivirusSignatureAge = $raw.AntivirusSignatureAge
    }
} catch { $errors.Add("Estado da proteção: $($_.Exception.Message)") }
try {
    if (Get-Command Get-MpThreatDetection -ErrorAction SilentlyContinue) {
        $allDetections = @(Get-MpThreatDetection | Sort-Object InitialDetectionTime -Descending)
        $detectionsQuerySucceeded = $true
        $detections = @($allDetections | Select-Object -First 25 | ForEach-Object {
            $errorInfo = Get-ThreatErrorInfo $_.ThreatStatusErrorCode
            [ordered]@{
                ThreatID = $_.ThreatID
                DetectionID = $_.DetectionID
                ThreatStatusID = $_.ThreatStatusID
                ThreatStatusLabel = Get-ThreatStatusLabel $_.ThreatStatusID
                ThreatStatusErrorCode = $_.ThreatStatusErrorCode
                ThreatStatusErrorHex = $errorInfo.HexCode
                ThreatStatusErrorLabel = $errorInfo.Label
                ThreatStatusErrorGuidance = $errorInfo.Guidance
                DetectionSourceTypeID = $_.DetectionSourceTypeID
                DetectionSourceLabel = Get-DetectionSourceLabel $_.DetectionSourceTypeID
                ActionSuccess = $_.ActionSuccess
                InitialDetectionTime = Convert-MpDate $_.InitialDetectionTime
                LastThreatStatusChangeTime = Convert-MpDate $_.LastThreatStatusChangeTime
                RemediationTime = Convert-MpDate $_.RemediationTime
                Resources = @($_.Resources)
                ProcessName = $_.ProcessName
                DomainUser = $_.DomainUser
                CleaningActionID = $_.CleaningActionID
                CleaningActionLabel = $null
                CurrentThreatExecutionStatusID = $_.CurrentThreatExecutionStatusID
                CurrentThreatExecutionStatusLabel = Get-ExecutionStatusLabel $_.CurrentThreatExecutionStatusID
            }
        })
    } else { $errors.Add('Histórico: cmdlet Get-MpThreatDetection indisponível.') }
} catch { $errors.Add("Histórico de detecções: $($_.Exception.Message)") }
try {
    if (Get-Command Get-MpThreat -ErrorAction SilentlyContinue) {
        $threats = @(Get-MpThreat | ForEach-Object {
            [ordered]@{
                ThreatID = $_.ThreatID
                ThreatName = $_.ThreatName
                SeverityID = $_.SeverityID
                SeverityLabel = Get-SeverityLabel $_.SeverityID
                CategoryID = $_.CategoryID
                IsActive = $_.IsActive
                DidThreatExecute = $_.DidThreatExecute
            }
        })
        $threatsQuerySucceeded = $true
    } else { $errors.Add('Detalhes das ameaças: cmdlet Get-MpThreat indisponível.') }
} catch { $errors.Add("Detalhes das ameaças: $($_.Exception.Message)") }
try {
    $services = @(Get-CimInstance Win32_Service -Filter "Name='WinDefend' OR Name='WdNisSvc' OR Name='SecurityHealthService' OR Name='Sense'" |
        Select-Object Name, State, StartMode, ExitCode)
} catch { $errors.Add("Serviços: $($_.Exception.Message)") }
$activeThreatCount = if ($threatsQuerySucceeded) { @($threats | Where-Object { $_.IsActive -eq $true }).Count } else { $null }
$inconclusiveRemediationCount = if ($detectionsQuerySucceeded) {
    @($allDetections | Where-Object {
        $_.ThreatStatusID -eq 103 -and $null -ne $_.ThreatStatusErrorCode -and [int64]$_.ThreatStatusErrorCode -eq -2142207965
    }).Count
} else { $null }
$unresolvedDetectionCount = if ($detectionsQuerySucceeded) {
    @($allDetections | Where-Object {
        $_.ThreatStatusID -in @(1, 102, 103, 104, 107) -and -not (
            $_.ThreatStatusID -eq 103 -and $null -ne $_.ThreatStatusErrorCode -and [int64]$_.ThreatStatusErrorCode -eq -2142207965
        )
    }).Count
} else { $null }
$abandonedDetectionCount = if ($detectionsQuerySucceeded) { @($allDetections | Where-Object { $_.ThreatStatusID -eq 106 }).Count } else { $null }
$protectionState = if ($null -eq $status) { 'unavailable' } elseif ($status.AntivirusEnabled -and $status.RealTimeProtectionEnabled) { 'protected' } else { 'attention_required' }
$threatState = if (-not $threatsQuerySucceeded -or -not $detectionsQuerySucceeded) { 'incomplete' } elseif ($activeThreatCount -gt 0) { 'active_threats' } elseif ($unresolvedDetectionCount -gt 0) { 'unresolved_detections' } elseif ($inconclusiveRemediationCount -gt 0) { 'remediation_inconclusive' } else { 'no_active_threats_reported' }
$assessmentComplete = ($threatsQuerySucceeded -and $detectionsQuerySucceeded -and $null -ne $status)
$attentionRequired = if (-not $assessmentComplete) { $null } else { ($activeThreatCount -gt 0 -or $unresolvedDetectionCount -gt 0 -or $inconclusiveRemediationCount -gt 0 -or $protectionState -eq 'attention_required') }
$assessment = [ordered]@{
    protection_state = $protectionState
    threat_state = $threatState
    assessment_state = if ($assessmentComplete) { 'complete' } else { 'partial' }
    active_threat_count = $activeThreatCount
    unresolved_detection_count = $unresolvedDetectionCount
    inconclusive_remediation_count = $inconclusiveRemediationCount
    abandoned_detection_count = $abandonedDetectionCount
    attention_required = $attentionRequired
    history_total_count = if ($detectionsQuerySucceeded) { $allDetections.Count } else { $null }
    history_returned_count = if ($detectionsQuerySucceeded) { $detections.Count } else { $null }
    history_truncated = ($detectionsQuerySucceeded -and $allDetections.Count -gt $detections.Count)
}
$state = if ($null -eq $status) { 'unavailable' } elseif ($errors.Count -gt 0) { 'partial' } else { 'available' }
[ordered]@{
    state = $state
    collected_at = (Get-Date).ToUniversalTime().ToString('o')
    assessment = $assessment
    protection = $status
    detections = @($detections)
    threats = @($threats)
    services = @($services)
    errors = @($errors)
} | ConvertTo-Json -Depth 7 -Compress
"#;
        let mut command = Command::new("powershell");
        command
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(target_os = "windows")]
        command.creation_flags(0x08000000);
        let output = command.output().map_err(|error| format!("Não foi possível consultar o Microsoft Defender: {error}"))?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            return Err(format!("A consulta do Microsoft Defender falhou: {}", detail.trim()));
        }
        let stdout = String::from_utf8(output.stdout)
            .map_err(|error| format!("A resposta do Microsoft Defender não está em UTF-8: {error}"))?;
        let report = serde_json::from_str::<serde_json::Value>(stdout.trim())
            .map_err(|error| format!("Não foi possível interpretar a resposta do Microsoft Defender: {error}"))?;
        Ok(DefenderDiagnosticSnapshot { report })
    })
    .await
    .map_err(|error| format!("Falha ao aguardar a consulta do Microsoft Defender: {error}"))?
}

#[derive(Clone, Serialize)]
struct FirewallFolderPreview {
    folder_path: String,
    executables: Vec<String>,
    total_count: usize,
    truncated: bool,
}

/// Varre executáveis sem seguir links simbólicos/reparse points e sem alterar regras.
fn firewall_path_without_extended_prefix(path: &std::path::Path) -> String {
    let value = path.to_string_lossy();
    if let Some(unc_path) = value.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{}", unc_path)
    } else {
        value
            .strip_prefix(r"\\?\")
            .unwrap_or(value.as_ref())
            .to_string()
    }
}

fn collect_firewall_folder_preview(folder_path: &str) -> Result<FirewallFolderPreview, String> {
    use std::path::Path;

    let requested = Path::new(folder_path.trim());
    if folder_path.trim().is_empty() {
        return Err("Informe o caminho de uma pasta.".into());
    }
    let root = requested
        .canonicalize()
        .map_err(|error| format!("Não foi possível acessar a pasta informada: {error}"))?;
    if !root.is_dir() {
        return Err("O caminho informado não é uma pasta.".into());
    }

    let mut pending = vec![root.clone()];
    let mut executables = Vec::new();
    let mut truncated = false;
    const MAX_EXECUTABLES: usize = 5000;

    while let Some(directory) = pending.pop() {
        let entries = std::fs::read_dir(&directory).map_err(|error| {
            format!(
                "Não foi possível enumerar '{}': {error}",
                directory.display()
            )
        })?;
        for entry in entries {
            let entry = entry.map_err(|error| {
                format!(
                    "Falha ao enumerar conteúdo de '{}': {error}",
                    directory.display()
                )
            })?;
            let file_type = entry.file_type().map_err(|error| {
                format!(
                    "Não foi possível consultar '{}': {error}",
                    entry.path().display()
                )
            })?;
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                pending.push(path);
            } else if file_type.is_file()
                && path
                    .extension()
                    .and_then(|value| value.to_str())
                    .map(|value| value.eq_ignore_ascii_case("exe"))
                    .unwrap_or(false)
            {
                if executables.len() >= MAX_EXECUTABLES {
                    truncated = true;
                    break;
                }
                executables.push(firewall_path_without_extended_prefix(&path));
            }
        }
        if truncated {
            break;
        }
    }

    executables.sort_unstable_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    let total_count = executables.len();
    Ok(FirewallFolderPreview {
        folder_path: firewall_path_without_extended_prefix(&root),
        executables,
        total_count,
        truncated,
    })
}

#[tauri::command]
async fn preview_firewall_folder(folder_path: String) -> Result<FirewallFolderPreview, String> {
    tauri::async_runtime::spawn_blocking(move || collect_firewall_folder_preview(&folder_path))
        .await
        .map_err(|error| format!("Falha ao aguardar a varredura da pasta: {error}"))?
}

#[derive(Clone, Serialize, serde::Deserialize)]
struct FirewallRuleApplyResult {
    created_count: usize,
    existing_count: usize,
    failed_count: usize,
    failures: Vec<String>,
}

#[cfg(target_os = "windows")]
fn apply_firewall_folder_rules(
    folder_path: &str,
    direction: &str,
) -> Result<FirewallRuleApplyResult, String> {
    let preview = collect_firewall_folder_preview(folder_path)?;
    if preview.truncated {
        return Err(
            "A pasta contém mais de 5.000 executáveis. Refine a seleção antes de criar regras."
                .into(),
        );
    }
    if preview.executables.is_empty() {
        return Err("Nenhum executável foi encontrado na pasta selecionada.".into());
    }

    let directions: &[&str] = match direction {
        "in" => &["Inbound"],
        "out" => &["Outbound"],
        "both" => &["Inbound", "Outbound"],
        _ => return Err("Direção de regra inválida.".into()),
    };
    let encoded = serde_json::to_string(&preview.executables)
        .map_err(|error| format!("Não foi possível preparar a lista de executáveis: {error}"))?;
    let encoded = encoded.replace('\'', "''");
    let direction_list = directions
        .iter()
        .map(|value| format!("'{value}'"))
        .collect::<Vec<_>>()
        .join(",");
    let script = format!(
        r#"$ErrorActionPreference='Stop'
$items=ConvertFrom-Json -InputObject '{encoded}'
$directions=@({direction_list})
$group='QBoa Digital - Bloqueio por aplicativo'
$created=0
$existingCount=0
$failures=New-Object System.Collections.Generic.List[string]
foreach($exe in $items) {{
  foreach($ruleDirection in $directions) {{
    try {{
      $fullPath=[System.IO.Path]::GetFullPath([string]$exe)
      if(-not (Test-Path -LiteralPath $fullPath -PathType Leaf)) {{ throw 'O executável não existe mais.' }}
      $normalized=$fullPath.ToLowerInvariant()
      $sha=[System.Security.Cryptography.SHA256]::Create()
      try {{ $hash=[BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($normalized))).Replace('-','') }} finally {{ $sha.Dispose() }}
      $suffix=if($ruleDirection -eq 'Inbound') {{ 'IN' }} else {{ 'OUT' }}
      $name='QBoaDigital-' + $hash.Substring(0,32) + '-' + $suffix
      $rule=Get-NetFirewallRule -Name $name -ErrorAction SilentlyContinue
      if($rule) {{
        if($rule.Group -ne $group) {{ throw 'Já existe uma regra com o identificador reservado, mas ela não pertence ao QBoa.' }}
        $filter=Get-NetFirewallApplicationFilter -AssociatedNetFirewallRule $rule -ErrorAction Stop
        if(-not [string]::Equals([string]$filter.Program,$fullPath,[StringComparison]::OrdinalIgnoreCase)) {{ throw 'A regra existente aponta para outro executável; nenhuma alteração foi feita nela.' }}
        $existingCount = $existingCount + 1
      }} else {{
        $displayName='QBoa · Bloquear ' + [System.IO.Path]::GetFileName($fullPath)
        New-NetFirewallRule -Name $name -DisplayName $displayName -Group $group -Direction $ruleDirection -Program $fullPath -Action Block -Enabled True -Profile Any -ErrorAction Stop | Out-Null
        $created = $created + 1
      }}
    }} catch {{
      $failures.Add(([string]$exe + ' [' + [string]$ruleDirection + ']: ' + $_.Exception.Message))
    }}
  }}
}}
$result=[pscustomobject]@{{created_count=$created;existing_count=$existingCount;failed_count=$failures.Count;failures=@($failures)}}
ConvertTo-Json -InputObject $result -Depth 4 -Compress"#
    );

    let mut command = Command::new("powershell");
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        &format!(
            "[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false); $OutputEncoding = New-Object System.Text.UTF8Encoding($false); {script}"
        ),
    ]);
    command.creation_flags(0x08000000);
    let output = command.output().map_err(|error| {
        format!("Não foi possível iniciar o gerenciamento do Firewall: {error}")
    })?;
    if !output.status.success() {
        return Err(format!(
            "O Windows não conseguiu criar as regras do Firewall: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice::<FirewallRuleApplyResult>(&output.stdout)
        .map_err(|error| format!("A resposta do Firewall não pôde ser interpretada: {error}"))
}

#[cfg(not(target_os = "windows"))]
fn apply_firewall_folder_rules(
    _folder_path: &str,
    _direction: &str,
) -> Result<FirewallRuleApplyResult, String> {
    Err("A criação de regras do Firewall está disponível somente no Windows.".into())
}

#[tauri::command]
async fn create_firewall_folder_rules(
    folder_path: String,
    direction: String,
) -> Result<FirewallRuleApplyResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        apply_firewall_folder_rules(&folder_path, &direction)
    })
    .await
    .map_err(|error| format!("Falha ao aguardar a criação das regras do Firewall: {error}"))?
}

#[derive(Clone, Serialize)]
struct NetworkDiagnosticsSnapshot {
    report: network_diagnostic::NetworkDiagnosticsReport,
}

#[tauri::command]
async fn run_network_diagnostics() -> Result<NetworkDiagnosticsSnapshot, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let collection = technical_inventory_collectors::collect_network_category()?;
        let adapters = collection
            .data
            .map(|data| data.adapters)
            .unwrap_or_default();
        Ok(NetworkDiagnosticsSnapshot {
            report: network_diagnostic::run_network_diagnostics(&adapters),
        })
    })
    .await
    .map_err(|error| format!("Falha ao aguardar o diagnóstico de rede: {error}"))?
}

#[tauri::command]
async fn get_official_service_statuses(
) -> Result<Vec<network_diagnostic::OfficialServiceStatus>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        Ok(network_diagnostic::run_official_service_status_checks())
    })
    .await
    .map_err(|error| format!("Falha ao aguardar a consulta dos status oficiais: {error}"))?
}

#[derive(Clone, Serialize)]
struct TechnicalInventoryStorageSnapshot {
    storage: technical_inventory::CategoryCollection<technical_inventory::StorageCategory>,
}

#[tauri::command]
fn get_technical_inventory_storage_snapshot() -> Result<TechnicalInventoryStorageSnapshot, String> {
    let storage = technical_inventory_storage::collect_storage_category()?;
    Ok(TechnicalInventoryStorageSnapshot { storage })
}

/// Enumera e classifica volumes; não inicia verificação nem altera o armazenamento.
#[tauri::command]
fn get_storage_integrity_candidates(
) -> Result<Vec<storage_integrity::StorageIntegrityCandidate>, String> {
    let collection = technical_inventory_storage::collect_storage_category()?;
    let storage = collection
        .data
        .ok_or_else(|| "A coleta de armazenamento não retornou dados.".to_string())?;
    Ok(storage_integrity::classify_storage_volumes(&storage))
}

/// Revalida o volume antes de executar CHKDSK sem parâmetros de reparo.
#[tauri::command]
async fn run_storage_integrity_check(
    volume_id: String,
    drive_letter: String,
) -> Result<storage_integrity::StorageIntegrityReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let collection = technical_inventory_storage::collect_storage_category()?;
        let storage = collection
            .data
            .ok_or_else(|| "A coleta de armazenamento não retornou dados.".to_string())?;
        let candidates = storage_integrity::classify_storage_volumes(&storage);
        let candidate = candidates
            .into_iter()
            .find(|candidate| candidate.volume.volume_id == volume_id)
            .ok_or_else(|| {
                "O volume não consta mais na enumeração atual; a verificação foi bloqueada."
                    .to_string()
            })?;

        if candidate.volume.drive_letter.as_deref() != Some(drive_letter.as_str()) {
            return Err(
                "A letra do volume mudou desde a seleção; a verificação foi bloqueada.".into(),
            );
        }

        Ok(storage_integrity_executor::execute(candidate))
    })
    .await
    .map_err(|error| format!("Falha ao aguardar o executor de integridade: {error}"))?
}

#[derive(Clone, Serialize)]
struct ServiceProfileState {
    system: service_profiles::DetectedSystem,
    profile: service_profiles::ServiceProfileFile,
    products: Vec<service_profiles::ProductProfile>,
}

#[tauri::command]
async fn list_windows_services() -> Result<Vec<service_manager::ServiceEntry>, String> {
    service_manager::list_services()
}

#[tauri::command]
async fn manage_windows_service(
    name: String,
    action: String,
    start_type: Option<String>,
) -> Result<String, String> {
    service_manager::manage_service(&name, &action, start_type.as_deref())
}

#[tauri::command]
async fn repair_windows_update(app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || windows_update::repair(app))
        .await
        .map_err(|error| format!("Falha ao aguardar a recuperação do Windows Update: {error}"))?
}

#[tauri::command]
fn cancel_windows_update_repair() -> Result<(), String> {
    windows_update::cancel()
}

#[tauri::command]
async fn get_service_profile_state() -> Result<ServiceProfileState, String> {
    let mut backend = service_profiles::WindowsServiceProfileBackend::default();
    let system = backend.detect_system()?;
    service_profiles::capture_initial_baseline(&mut backend, &system)?;
    let profile = service_profiles::system_profile(&system)?;
    Ok(ServiceProfileState {
        system,
        profile,
        products: service_profiles::product_profiles(),
    })
}

#[tauri::command]
async fn preview_service_profile(
    profile: service_profiles::ProductProfile,
) -> Result<service_profiles::ServicePreview, String> {
    let mut backend = service_profiles::WindowsServiceProfileBackend::default();
    let system = backend.detect_system()?;
    let service_profile = service_profiles::system_profile(&system)?;
    Ok(service_profiles::preview(
        &system,
        &service_profile,
        profile,
    ))
}

#[tauri::command]
async fn apply_service_profile(
    profile: service_profiles::ProductProfile,
    changes: Vec<service_profiles::ServiceProfileOverride>,
) -> Result<(), String> {
    let mut backend = service_profiles::WindowsServiceProfileBackend::default();
    let system = backend.detect_system()?;
    let service_profile = service_profiles::system_profile(&system)?;
    service_profiles::apply_profile_with_overrides(&mut backend, &service_profile, profile, changes)
}

#[tauri::command]
async fn restore_windows_service_defaults() -> Result<(), String> {
    let mut backend = service_profiles::WindowsServiceProfileBackend::default();
    let system = backend.detect_system()?;
    let profile = service_profiles::system_profile(&system)?;
    service_profiles::restore_windows_defaults(&mut backend, &profile)
}

#[tauri::command]
async fn undo_service_profile_changes() -> Result<(), String> {
    let mut backend = service_profiles::WindowsServiceProfileBackend::default();
    let system = backend.detect_system()?;
    let profile = service_profiles::system_profile(&system)?;
    service_profiles::undo_last_application(&mut backend, &profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c08_inicio_concorrente_registra_no_maximo_uma_operacao_ativa() {
        use std::sync::{Arc, Barrier};

        let safety = Arc::new(Mutex::new(SafetyManager::new()));
        let barrier = Arc::new(Barrier::new(3));
        let mut workers = Vec::new();

        for task_id in ["limpeza_leve", "diagnostico_sfc"] {
            let safety = Arc::clone(&safety);
            let barrier = Arc::clone(&barrier);
            workers.push(std::thread::spawn(move || {
                barrier.wait();

                // Mantém a mesma ordem de sincronização usada pelos comandos:
                // gate global primeiro, registro protegido pelo SafetyManager depois.
                let _start_guard = operation_start_gate()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                safety
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .try_register_execution(task_id)
            }));
        }

        barrier.wait();

        let results: Vec<_> = workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .expect("worker de início não pode entrar em panic")
            })
            .collect();

        assert_eq!(
            results.iter().filter(|result| result.is_ok()).count(),
            1,
            "somente uma das operações concorrentes pode ser aceita"
        );
        assert_eq!(
            results.iter().filter(|result| result.is_err()).count(),
            1,
            "a operação concorrente deve ser recusada enquanto a vencedora estiver ativa"
        );
        assert!(safety
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_task_running());
    }

    #[test]
    fn c08_operacao_em_cancelamento_continua_bloqueando_novo_inicio() {
        let mut safety = SafetyManager::new();
        let active = safety.try_register_execution("limpeza_leve").unwrap();

        assert!(safety.cancel_execution(&active.execution_id));
        assert!(safety.is_task_running());
        assert!(safety.try_register_execution("diagnostico_sfc").is_err());
    }

    #[test]
    fn c08_operacao_terminal_libera_novo_inicio() {
        let mut safety = SafetyManager::new();
        let active = safety.try_register_execution("limpeza_leve").unwrap();

        safety.finish_execution(&active.execution_id, "completed");

        assert!(!safety.is_task_running());
        assert!(safety.try_register_execution("diagnostico_sfc").is_ok());
    }

    #[test]
    fn desligamento_depende_da_opcao_atual_e_de_resultado_nao_cancelado() {
        assert!(should_schedule_shutdown(true, "completed"));
        assert!(should_schedule_shutdown(true, "partial"));
        assert!(!should_schedule_shutdown(false, "completed"));
        assert!(!should_schedule_shutdown(true, "cancelled"));
        assert!(!should_schedule_shutdown(true, "failed"));
    }

    #[test]
    fn limpeza_media_exige_ponto_de_restauracao_preparado_antes_do_inicio() {
        let task = resolve_task("limpeza_media").unwrap().unwrap();
        assert!(task.risk.requires_restore_point());
        assert!(!task.creates_restore_point);
        let prepared = PreparedCleanup {
            created_at: Instant::now(),
            task_id: task.id.clone(),
            reset_base_required: false,
            restore_point_required: true,
            restore_point: Some(Err("VSS indisponível".to_string())),
        };
        assert!(resolve_prepared_cleanup(&task.id, prepared.clone(), false).is_err());
        let approved = resolve_prepared_cleanup(&task.id, prepared, true).unwrap();
        assert!(approved.restore_point_required);
        assert!(approved.restore_point.is_none());
        assert_eq!(
            approved.restore_point_error.as_deref(),
            Some("VSS indisponível")
        );
    }

    #[test]
    fn ponto_de_restauracao_preparado_e_reutilizado_sem_segunda_confirmacao() {
        let prepared = PreparedCleanup {
            created_at: Instant::now(),
            task_id: "limpeza_media".to_string(),
            reset_base_required: false,
            restore_point_required: true,
            restore_point: Some(Ok("Windows Restore Point: teste".to_string())),
        };
        let resolved = resolve_prepared_cleanup("limpeza_media", prepared, false).unwrap();
        assert_eq!(
            resolved.restore_point.as_deref(),
            Some("Windows Restore Point: teste")
        );
        assert!(resolved.restore_point_error.is_none());
    }

    #[test]
    fn preparacao_nao_pode_ser_reutilizada_por_outra_tarefa() {
        let prepared = PreparedCleanup {
            created_at: Instant::now(),
            task_id: "limpeza_media".to_string(),
            reset_base_required: false,
            restore_point_required: true,
            restore_point: Some(Ok("ponto".to_string())),
        };
        assert!(resolve_prepared_cleanup("limpeza_pesada", prepared, false).is_err());
    }

    #[test]
    fn tarefas_de_manutencao_exigem_preparacao_e_diagnosticos_preservam_ciclo_proprio() {
        let cleanup = resolve_task("limpeza_media").unwrap().unwrap();
        let debloat = resolve_task("desengordurar_telemetria").unwrap().unwrap();
        let diagnostic = resolve_task("diagnostico_sfc").unwrap().unwrap();
        assert!(requires_cleanup_preparation(&cleanup));
        assert!(requires_cleanup_preparation(&debloat));
        assert!(!requires_cleanup_preparation(&diagnostic));
    }

    #[test]
    fn token_de_preparacao_so_pode_ser_consumido_uma_vez() {
        let token = format!(
            "teste-prep-{}",
            PREPARATION_COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        prepared_cleanups().lock().unwrap().insert(
            token.clone(),
            PreparedCleanup {
                created_at: Instant::now(),
                task_id: "limpeza_leve".to_string(),
                reset_base_required: false,
                restore_point_required: false,
                restore_point: None,
            },
        );
        assert!(take_prepared_cleanup(&token, "limpeza_leve", false).is_ok());
        assert!(take_prepared_cleanup(&token, "limpeza_leve", false).is_err());
    }

    #[test]
    fn token_de_preparacao_expirado_e_descartado_automaticamente() {
        let token = format!(
            "teste-prep-expirado-{}",
            PREPARATION_COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        prepared_cleanups().lock().unwrap().insert(
            token.clone(),
            PreparedCleanup {
                task_id: "limpeza_leve".to_string(),
                created_at: Instant::now() - PREPARATION_TOKEN_TTL - Duration::from_secs(1),
                reset_base_required: false,
                restore_point_required: false,
                restore_point: None,
            },
        );

        assert!(take_prepared_cleanup(&token, "limpeza_leve", false).is_err());
        assert!(!prepared_cleanups().lock().unwrap().contains_key(&token));
    }

    #[test]
    fn autorizacao_de_resetbase_e_preservada_na_preparacao() {
        let prepared = PreparedCleanup {
            created_at: Instant::now(),
            task_id: "limpeza_pesada".to_string(),
            reset_base_required: true,
            restore_point_required: false,
            restore_point: None,
        };
        let resolved = resolve_prepared_cleanup("limpeza_pesada", prepared, false).unwrap();
        assert!(resolved.reset_base_required);
    }

    #[test]
    fn reset_base_confirmation_is_required_before_heavy_cleanup_is_released() {
        assert!(reset_base_confirmation_required("limpeza_pesada", false));
        assert!(!reset_base_confirmation_required("limpeza_pesada", true));
        assert!(!reset_base_confirmation_required("limpeza_media", false));
    }

    #[test]
    fn heavy_cleanup_fails_closed_without_reset_base_authorization() {
        assert!(validate_reset_base_authorization("limpeza_pesada", false, false).is_err());
        assert!(validate_reset_base_authorization("limpeza_pesada", false, true).is_ok());
        assert!(validate_reset_base_authorization("limpeza_pesada", true, false).is_ok());
    }
    #[test]
    fn known_tasks_are_resolved() {
        assert!(resolve_task("limpeza_leve").unwrap().is_some());
        assert!(resolve_task("desengordurar_telemetria").unwrap().is_some());
        assert!(resolve_task("diagnostico_sfc").unwrap().is_some());
    }

    #[test]
    fn resumo_agregado_de_erros_e_contabilizado_sem_duplicacao() {
        let output = "Etapa: 1 falha(s).\n- Total de erros durante execução: 1";
        assert_eq!(parse_cleanup_metrics(output).3, 1);
        let output =
            "Etapa A: 1 falha(s).\nEtapa B: 2 falha(s).\n- Total de erros durante execução: 3";
        assert_eq!(parse_cleanup_metrics(output).3, 3);
    }

    #[test]
    fn resumo_com_erro_nao_pode_terminar_com_sucesso_integral() {
        assert_eq!(
            operation_contracts::cleanup_result_state(
                parse_cleanup_metrics("- Total de erros durante execução: 1").3
            ),
            operation_contracts::CleanupExecutionState::PartiallyCompleted
        );
        assert_eq!(
            operation_contracts::cleanup_result_state(
                parse_cleanup_metrics("- Total de erros durante execução: 0").3
            ),
            operation_contracts::CleanupExecutionState::Completed
        );
    }

    #[test]
    fn unknown_tasks_are_rejected() {
        let registry = TaskRegistry::try_new().unwrap();
        assert!(registry.resolve("task_inexistente").is_none());
    }

    #[test]
    fn confirmation_timeout_fails_closed() {
        let (_sender, receiver) = mpsc::channel();
        assert_eq!(
            receive_confirmation(&receiver, Duration::from_millis(1)),
            ConfirmationWait::TimedOut
        );
    }

    #[test]
    fn disconnected_confirmation_fails_closed() {
        let (sender, receiver) = mpsc::channel();
        drop(sender);
        assert_eq!(
            receive_confirmation(&receiver, Duration::from_secs(1)),
            ConfirmationWait::Disconnected
        );
    }

    #[test]
    fn explicit_confirmation_response_is_respected() {
        let (sender, receiver) = mpsc::channel();
        sender.send(true).unwrap();
        assert_eq!(
            receive_confirmation(&receiver, Duration::from_secs(1)),
            ConfirmationWait::Answered(true)
        );
    }

    #[test]
    fn execution_log_humanizer_translates_internal_events() {
        assert_eq!(
            humanize_execution_log("task-started task_id=limpeza_leve"),
            "Tarefa iniciada: tarefa=limpeza_leve"
        );
        assert_eq!(
            humanize_execution_log("started pid=123 command=dism args=[/Online]"),
            "Comando iniciado: processo=123 comando=dism argumentos=[/Online]"
        );
    }

    #[test]
    fn cancellation_rejects_execution_belonging_to_another_task() {
        let mut safety = SafetyManager::new();
        let execution = safety.try_register_execution("task-a").unwrap();
        assert!(validate_execution_task(&safety, "task-b", &execution.execution_id).is_err());
        assert!(validate_execution_task(&safety, "task-a", &execution.execution_id).is_ok());
    }

    #[test]
    fn cancellation_rejects_finished_execution() {
        let mut safety = SafetyManager::new();
        let execution = safety.try_register_execution("task-a").unwrap();
        safety.finish_execution(&execution.execution_id, "completed");
        assert!(validate_execution_task(&safety, "task-a", &execution.execution_id).is_err());
    }
}

#[tauri::command]
fn open_devtools(app: AppHandle) -> Result<(), String> {
    #[cfg(feature = "devtools")]
    {
        let main_window = app
            .get_webview_window("main")
            .ok_or_else(|| "A janela principal do QBoa não foi encontrada.".to_string())?;
        main_window.open_devtools();
        return Ok(());
    }

    #[cfg(not(feature = "devtools"))]
    {
        let _ = app;
        Err("O inspetor está disponível somente em builds de desenvolvimento.".to_string())
    }
}

#[tauri::command]
fn finish_startup(app: AppHandle) -> Result<(), String> {
    let main_window = app
        .get_webview_window("main")
        .ok_or_else(|| "A janela principal do QBoa não foi encontrada.".to_string())?;
    if let Some(splash) = app.get_webview_window("splashscreen") {
        let _ = splash.close();
    }
    main_window
        .show()
        .map_err(|error| format!("Não foi possível exibir a janela principal: {error}"))?;
    main_window
        .set_focus()
        .map_err(|error| format!("Não foi possível ativar a janela principal: {error}"))?;
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            open_devtools,
            finish_startup,
            get_tasks,
            prepare_cleanup,
            cancel_cleanup_preparation,
            run_task,
            set_shutdown_on_complete,
            respond_restore_point_failure,
            get_running_browsers,
            prepare_browser_cleanup,
            cancel_task,
            get_debloat_profile_tasks,
            create_restore_point,
            rollback_session,
            get_session_history,
            run_diagnostic_check,
            complete_diagnostic::update_complete_diagnostic_report,
            get_diagnostic_reports,
            list_storage_disks,
            run_storage_diagnostic,
            get_storage_diagnostic_reports,
            start_memory_test,
            get_memory_test_session,
            get_memory_diagnostic_reports,
            cancel_memory_test,
            get_memory_inventory,
            get_cpu_inventory,
            install_pawnio,
            start_cpu_test,
            get_cpu_test_session,
            cancel_cpu_test,
            get_cpu_diagnostic_reports,
            get_gpu_inventory,
            start_gpu_test,
            get_gpu_test_session,
            cancel_gpu_test,
            get_gpu_diagnostic_reports,
            get_capability_inventory,
            get_technical_inventory_system_snapshot,
            get_technical_inventory_firmware_snapshot,
            get_technical_inventory_cpu_snapshot,
            get_technical_inventory_memory_snapshot,
            get_technical_inventory_gpu_snapshot,
            get_technical_inventory_display_snapshot,
            get_technical_inventory_audio_snapshot,
            get_technical_inventory_audio_enhancements_snapshot,
            get_technical_inventory_network_snapshot,
            run_network_diagnostics,
            get_official_service_statuses,
            get_defender_diagnostic_snapshot,
            preview_firewall_folder,
            create_firewall_folder_rules,
            get_technical_inventory_storage_snapshot,
            get_storage_integrity_candidates,
            run_storage_integrity_check,
            list_windows_services,
            manage_windows_service,
            repair_windows_update,
            cancel_windows_update_repair,
            get_service_profile_state,
            preview_service_profile,
            apply_service_profile,
            restore_windows_service_defaults,
            undo_service_profile_changes
        ])
        .run(tauri::generate_context!())
        .expect("erro ao rodar o Qboa Digital");
}
