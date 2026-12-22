use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
use tauri::{AppHandle, Emitter};

static CANCEL_FILE: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

fn cancel_file() -> &'static Mutex<Option<PathBuf>> {
    CANCEL_FILE.get_or_init(|| Mutex::new(None))
}

pub(crate) fn cancel() -> Result<(), String> {
    let path = cancel_file()
        .lock()
        .map_err(|_| "Não foi possível acessar o estado da recuperação.".to_string())?
        .clone()
        .ok_or_else(|| "Não há recuperação do Windows Update em execução.".to_string())?;
    std::fs::write(path, b"cancel")
        .map_err(|error| format!("Não foi possível solicitar o cancelamento: {error}"))
}

#[cfg(any(windows, test))]
const DIAGNOSTIC_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$utf8 = New-Object System.Text.UTF8Encoding($false)
[Console]::OutputEncoding = $utf8
$OutputEncoding = $utf8
$queryErrors = [System.Collections.Generic.List[string]]::new()
$services = [System.Collections.Generic.List[object]]::new()
foreach ($name in @('wuauserv', 'BITS', 'CryptSvc', 'UsoSvc', 'DoSvc', 'WaaSMedicSvc', 'InstallService')) {
  try {
    $service = Get-CimInstance -ClassName Win32_Service -Filter "Name='$name'" -ErrorAction Stop
    if ($service) {
      $services.Add([pscustomobject]@{
        name = [string]$service.Name
        display_name = [string]$service.DisplayName
        state = [string]$service.State
        start_mode = [string]$service.StartMode
      })
    }
  } catch {
    $queryErrors.Add("Serviço ${name}: $($_.Exception.Message)")
  }
}
$policies = [System.Collections.Generic.List[object]]::new()
$policyTargets = @(
  @{ Path = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate'; Names = @('DisableWindowsUpdateAccess', 'SetDisableUXWUAccess') },
  @{ Path = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU'; Names = @('NoAutoUpdate') }
)
foreach ($target in $policyTargets) {
  foreach ($name in $target.Names) {
    try {
      if (Test-Path -LiteralPath $target.Path) {
        $item = Get-ItemProperty -LiteralPath $target.Path -Name $name -ErrorAction SilentlyContinue
        if ($null -ne $item -and $null -ne $item.$name) {
          $policies.Add([pscustomobject]@{
            path = $target.Path
            name = $name
            value = $item.$name
          })
        }
      }
    } catch {
      $queryErrors.Add("Política ${name}: $($_.Exception.Message)")
    }
  }
}
$taskCount = 0
$disabledTaskCount = 0
foreach ($taskPath in @('\Microsoft\Windows\WindowsUpdate\', '\Microsoft\Windows\UpdateOrchestrator\')) {
  try {
    $tasks = @(Get-ScheduledTask -TaskPath $taskPath -ErrorAction SilentlyContinue)
    $taskCount += $tasks.Count
    $disabledTaskCount += @($tasks | Where-Object { -not $_.Settings.Enabled }).Count
  } catch {
    $queryErrors.Add("Tarefas ${taskPath}: $($_.Exception.Message)")
  }
}
$rebootPending = $false
foreach ($path in @(
  'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired',
  'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending'
)) {
  if (Test-Path -LiteralPath $path) { $rebootPending = $true }
}
try {
  $rename = Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager' -Name PendingFileRenameOperations -ErrorAction SilentlyContinue
  if ($rename -and $rename.PendingFileRenameOperations) { $rebootPending = $true }
} catch {
  $queryErrors.Add("Estado de reinicialização: $($_.Exception.Message)")
}
[pscustomobject]@{
  services = @($services)
  policies = @($policies)
  scheduled_task_count = $taskCount
  disabled_scheduled_task_count = $disabledTaskCount
  reboot_pending = $rebootPending
  errors = @($queryErrors)
} | ConvertTo-Json -Compress -Depth 5
"#;

pub(crate) fn diagnostic_snapshot() -> Result<serde_json::Value, String> {
    #[cfg(not(windows))]
    {
        Err("O diagnóstico do Windows Update só está disponível no Windows.".into())
    }

    #[cfg(windows)]
    {
        let output = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                DIAGNOSTIC_SCRIPT,
            ])
            .creation_flags(0x08000000)
            .output()
            .map_err(|error| format!("Não foi possível consultar o Windows Update: {error}"))?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(if detail.is_empty() {
                "A consulta passiva do Windows Update falhou.".into()
            } else {
                detail
            });
        }
        serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("Resposta do diagnóstico do Windows Update inválida: {error}"))
    }
}

pub(crate) fn repair(app: AppHandle) -> Result<String, String> {
    #[cfg(not(windows))]
    {
        let _ = app;
        return Err("O reparo do Windows Update só está disponível no Windows.".to_string());
    }

    #[cfg(windows)]
    {
        let path = std::env::temp_dir().join(format!(
            "qboa-windows-update-cancel-{}.flag",
            std::process::id()
        ));
        if path.exists() {
            std::fs::remove_file(&path).map_err(|error| {
                format!("Não foi possível preparar o cancelamento anterior: {error}")
            })?;
        }
        {
            let mut active = cancel_file()
                .lock()
                .map_err(|_| "Não foi possível preparar o controle da recuperação.".to_string())?;
            if active.is_some() {
                return Err("A recuperação do Windows Update já está em execução.".to_string());
            }
            *active = Some(path.clone());
        }

        let result = (|| {
            let mut command = Command::new("powershell.exe");
            command
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    ENABLE_SCRIPT,
                ])
                .env("QBOA_CANCEL_FILE", &path)
                .creation_flags(0x08000000)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = command.spawn().map_err(|error| {
                format!("Não foi possível iniciar a recuperação do Windows Update: {error}")
            })?;
            let stdout = child.stdout.take().ok_or_else(|| {
                "Não foi possível acompanhar a recuperação do Windows Update.".to_string()
            })?;
            let stderr = child.stderr.take().ok_or_else(|| {
                "Não foi possível acompanhar os erros da recuperação.".to_string()
            })?;
            let stderr_reader = std::thread::spawn(move || {
                let mut output = String::new();
                let _ = BufReader::new(stderr).read_to_string(&mut output);
                output
            });
            let mut output = String::new();
            for line in BufReader::new(stdout).lines() {
                let line = line.map_err(|error| {
                    format!("Falha ao acompanhar a recuperação do Windows Update: {error}")
                })?;
                let visible_line = if let Some(message) = line.strip_prefix("QBOA_PROGRESS|") {
                    let _ = app.emit(
                        "qboa-windows-update-progress",
                        serde_json::json!({ "message": message }),
                    );
                    message
                } else {
                    line.as_str()
                };
                if !visible_line.is_empty() {
                    output.push_str(visible_line);
                    output.push('\n');
                }
            }
            let status = child.wait().map_err(|error| {
                format!("Não foi possível aguardar a recuperação do Windows Update: {error}")
            })?;
            let stderr = stderr_reader.join().unwrap_or_default();
            if status.code() == Some(1223) && path.exists() {
                let rollback_warnings = output.contains("Aviso durante a restauração:");
                return Ok(if rollback_warnings {
                    format!(
                        "Recuperação cancelada. A restauração terminou com avisos:\n{}",
                        output.trim()
                    )
                } else {
                    "Recuperação cancelada. As configurações anteriores foram restauradas."
                        .to_string()
                });
            }
            if status.success() {
                Ok(if output.trim().is_empty() {
                    "Recuperação do Windows Update concluída.".to_string()
                } else {
                    output.trim().to_string()
                })
            } else {
                let detail = if !stderr.trim().is_empty() {
                    stderr.trim().to_string()
                } else {
                    output.trim().to_string()
                };
                Err(if detail.is_empty() {
                    "A recuperação do Windows Update falhou.".to_string()
                } else {
                    detail
                })
            }
        })();

        let _ = std::fs::remove_file(&path);
        if let Ok(mut active) = cancel_file().lock() {
            *active = None;
        }
        result
    }
}

#[cfg(any(windows, test))]
const ENABLE_SCRIPT: &str = r#"
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
$OutputEncoding = New-Object System.Text.UTF8Encoding($false)
$ErrorActionPreference = 'Stop'
$cancelFile = $env:QBOA_CANCEL_FILE
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
  throw 'Execute o QBoa Digital como administrador para recuperar o Windows Update.'
}

$messages = [System.Collections.Generic.List[string]]::new()
$warnings = [System.Collections.Generic.List[string]]::new()
$policyTargets = @(
  @{ Path = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate'; Names = @('DisableWindowsUpdateAccess', 'SetDisableUXWUAccess') },
  @{ Path = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU'; Names = @('NoAutoUpdate') }
)
$policySnapshot = @()
foreach ($target in $policyTargets) {
  foreach ($valueName in $target.Names) {
    $exists = $false
    $value = $null
    if (Test-Path -LiteralPath $target.Path) {
      $item = Get-ItemProperty -LiteralPath $target.Path -Name $valueName -ErrorAction SilentlyContinue
      if ($null -ne $item -and $null -ne $item.$valueName) {
        $exists = $true
        $value = $item.$valueName
      }
    }
    $policySnapshot += [pscustomobject]@{ Path = $target.Path; Name = $valueName; Exists = $exists; Value = $value }
  }
}
$serviceNames = @('wuauserv', 'BITS', 'CryptSvc', 'UsoSvc', 'DoSvc', 'WaaSMedicSvc', 'InstallService')
$serviceSnapshot = @()
foreach ($name in $serviceNames) {
  $service = Get-CimInstance Win32_Service -Filter "Name='$name'" -ErrorAction SilentlyContinue
  if ($service) {
    $serviceSnapshot += [pscustomobject]@{ Name = $name; StartMode = $service.StartMode; State = $service.State }
  }
}
$taskSnapshot = @()
foreach ($taskPath in @('\Microsoft\Windows\WindowsUpdate\', '\Microsoft\Windows\UpdateOrchestrator\')) {
  foreach ($task in @(Get-ScheduledTask -TaskPath $taskPath -ErrorAction SilentlyContinue)) {
    $taskSnapshot += [pscustomobject]@{ TaskPath = $task.TaskPath; TaskName = $task.TaskName; Enabled = [bool]$task.Settings.Enabled }
  }
}

function Restore-PreviousState {
  Write-Output 'QBOA_PROGRESS|Cancelamento solicitado. Restaurando as configurações anteriores…'
  foreach ($entry in $policySnapshot) {
    try {
      if ($entry.Exists) {
        if (-not (Test-Path -LiteralPath $entry.Path)) { New-Item -Path $entry.Path -Force | Out-Null }
        New-ItemProperty -LiteralPath $entry.Path -Name $entry.Name -Value $entry.Value -PropertyType DWord -Force | Out-Null
      } elseif (Test-Path -LiteralPath $entry.Path) {
        Remove-ItemProperty -LiteralPath $entry.Path -Name $entry.Name -ErrorAction SilentlyContinue
      }
    } catch { $warnings.Add("Não foi possível restaurar a política $($entry.Name): $($_.Exception.Message)") }
  }
  foreach ($entry in $serviceSnapshot) {
    try {
      $start = switch ($entry.StartMode) { 'Auto' { 'auto' } 'Disabled' { 'disabled' } default { 'demand' } }
      & sc.exe config $entry.Name 'start=' $start | Out-Null
      if ($entry.State -eq 'Running') {
        Start-Service -Name $entry.Name -ErrorAction SilentlyContinue
      } else {
        Stop-Service -Name $entry.Name -Force -ErrorAction SilentlyContinue
      }
    } catch { $warnings.Add("Não foi possível restaurar o serviço $($entry.Name): $($_.Exception.Message)") }
  }
  foreach ($entry in $taskSnapshot) {
    try {
      $task = Get-ScheduledTask -TaskPath $entry.TaskPath -TaskName $entry.TaskName -ErrorAction SilentlyContinue
      if ($task) {
        if ($entry.Enabled) { Enable-ScheduledTask -InputObject $task -ErrorAction Stop | Out-Null }
        else { Disable-ScheduledTask -InputObject $task -ErrorAction Stop | Out-Null }
      }
    } catch { $warnings.Add("Não foi possível restaurar a tarefa $($entry.TaskName): $($_.Exception.Message)") }
  }
  foreach ($warning in $warnings) { Write-Output "QBOA_PROGRESS|Aviso durante a restauração: $warning" }
}
function Check-Cancel {
  if (Test-Path -LiteralPath $cancelFile) {
    Restore-PreviousState
    exit 1223
  }
}
trap {
  $failureMessage = $_.Exception.Message
  Restore-PreviousState
  Write-Output "QBOA_PROGRESS|Falha na recuperação: $failureMessage. Configurações anteriores restauradas quando possível."
  exit 1
}
Write-Output 'QBOA_PROGRESS|Preparação concluída. Verificando políticas locais…'
Check-Cancel

foreach ($target in $policyTargets) {
  if (-not (Test-Path -LiteralPath $target.Path)) { continue }
  foreach ($valueName in $target.Names) {
    $value = Get-ItemProperty -LiteralPath $target.Path -Name $valueName -ErrorAction SilentlyContinue
    if ($null -ne $value -and $null -ne $value.$valueName) {
      Remove-ItemProperty -LiteralPath $target.Path -Name $valueName -ErrorAction Stop
      $messages.Add("Bloqueio local removido: $valueName.")
    }
  }
}
Write-Output 'QBOA_PROGRESS|Políticas locais verificadas.'
Check-Cancel

$services = @(
  @{ Name = 'wuauserv'; Start = 'demand'; Required = $true },
  @{ Name = 'BITS'; Start = 'demand'; Required = $true },
  @{ Name = 'CryptSvc'; Start = 'auto'; Required = $true },
  @{ Name = 'UsoSvc'; Start = 'demand'; Required = $false },
  @{ Name = 'DoSvc'; Start = 'demand'; Required = $false },
  @{ Name = 'WaaSMedicSvc'; Start = 'demand'; Required = $false },
  @{ Name = 'InstallService'; Start = 'demand'; Required = $false }
)
foreach ($item in $services) {
  $service = Get-Service -Name $item.Name -ErrorAction SilentlyContinue
  if (-not $service) {
    if ($item.Required) { throw "Serviço essencial ausente: $($item.Name)." }
    $warnings.Add("Serviço opcional não encontrado: $($item.Name).")
    continue
  }
  & sc.exe config $item.Name 'start=' $item.Start | Out-Null
  if ($LASTEXITCODE -ne 0) {
    if ($item.Required) { throw "Não foi possível reconfigurar o serviço essencial $($item.Name)." }
    $warnings.Add("O Windows protegeu a configuração de $($item.Name); mantida a configuração atual.")
  } else {
    $messages.Add("Inicialização de $($item.Name) configurada.")
  }
}
Write-Output 'QBOA_PROGRESS|Configuração dos serviços concluída.'
Check-Cancel

foreach ($name in @('CryptSvc', 'BITS', 'wuauserv')) {
  try {
    $service = Get-Service -Name $name -ErrorAction Stop
    if ($service.Status -ne 'Running') { Start-Service -Name $name -ErrorAction Stop }
    $messages.Add("Serviço essencial disponível: $name.")
  } catch {
    throw "Não foi possível iniciar o serviço essencial ${name}: $($_.Exception.Message)"
  }
}
Write-Output 'QBOA_PROGRESS|Serviços essenciais iniciados.'
Check-Cancel

foreach ($taskPath in @('\Microsoft\Windows\WindowsUpdate\', '\Microsoft\Windows\UpdateOrchestrator\')) {
  try {
    $tasks = @(Get-ScheduledTask -TaskPath $taskPath -ErrorAction SilentlyContinue)
    foreach ($task in $tasks) {
      try { Enable-ScheduledTask -InputObject $task -ErrorAction Stop | Out-Null }
      catch { $warnings.Add("Não foi possível reativar a tarefa $($task.TaskName): $($_.Exception.Message)") }
    }
    if ($tasks.Count -gt 0) { $messages.Add("Tarefas de atualização verificadas em $taskPath.") }
  } catch { $warnings.Add("Não foi possível consultar as tarefas em ${taskPath}: $($_.Exception.Message)") }
}
Write-Output 'QBOA_PROGRESS|Tarefas agendadas verificadas.'
Check-Cancel

$messages | ForEach-Object { Write-Output "QBOA_PROGRESS|$_" }
$warnings | ForEach-Object { Write-Output "QBOA_PROGRESS|Aviso: $_" }
Write-Output 'QBOA_PROGRESS|Recuperação local concluída. Políticas corporativas ou de gerenciamento podem ser reaplicadas pelo Windows.'
"#;

#[cfg(test)]
mod tests {
    use super::{Command, DIAGNOSTIC_SCRIPT, ENABLE_SCRIPT};

    #[test]
    fn diagnostic_snapshot_is_read_only() {
        for command in [
            "Get-CimInstance",
            "Get-ItemProperty",
            "Get-ScheduledTask",
            "PendingFileRenameOperations",
        ] {
            assert!(super::DIAGNOSTIC_SCRIPT.contains(command));
        }
        for command in [
            "Set-Service",
            "Start-Service",
            "Stop-Service",
            "Remove-Item",
            "New-ItemProperty",
            "Set-ItemProperty",
            "Enable-ScheduledTask",
            "Disable-ScheduledTask",
        ] {
            assert!(!super::DIAGNOSTIC_SCRIPT.contains(command));
        }
    }

    #[test]
    fn repair_removes_only_known_local_blocking_policy_values() {
        assert!(ENABLE_SCRIPT.contains("'DisableWindowsUpdateAccess'"));
        assert!(ENABLE_SCRIPT.contains("'SetDisableUXWUAccess'"));
        assert!(ENABLE_SCRIPT.contains("'NoAutoUpdate'"));
        assert!(!ENABLE_SCRIPT.contains("Remove-Item -LiteralPath $policyPath -Recurse"));
    }

    #[test]
    fn repair_reconfigures_and_starts_required_services() {
        for service in ["wuauserv", "BITS", "CryptSvc"] {
            assert!(ENABLE_SCRIPT.contains(&format!("Name = '{service}'")));
        }
        assert!(ENABLE_SCRIPT.contains("foreach ($name in @('CryptSvc', 'BITS', 'wuauserv'))"));
        assert!(ENABLE_SCRIPT.contains("Start-Service -Name $name"));
    }

    #[test]
    fn repair_supports_checkpoint_cancellation_and_rollback() {
        assert!(ENABLE_SCRIPT.contains("function Check-Cancel"));
        assert!(ENABLE_SCRIPT.contains("function Restore-PreviousState"));
        assert!(ENABLE_SCRIPT.contains("QBOA_CANCEL_FILE"));
        assert!(ENABLE_SCRIPT.contains("exit 1223"));
    }

    #[test]
    fn repair_delimits_interpolated_powershell_variables() {
        assert!(ENABLE_SCRIPT.contains("${name}:"));
        assert!(ENABLE_SCRIPT.contains("${taskPath}:"));
        assert!(!ENABLE_SCRIPT.contains("$name:"));
        assert!(!ENABLE_SCRIPT.contains("$taskPath:"));
    }

    #[cfg(windows)]
    #[test]
    fn passive_diagnostic_powershell_script_parses_without_execution() {
        let parser = "$tokens = $null; $errors = $null; [System.Management.Automation.Language.Parser]::ParseInput($env:QBOA_TEST_SCRIPT, [ref]$tokens, [ref]$errors) | Out-Null; if ($errors.Count -gt 0) { $errors | ForEach-Object { Write-Error $_ }; exit 1 }";
        let output = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                parser,
            ])
            .env("QBOA_TEST_SCRIPT", DIAGNOSTIC_SCRIPT)
            .output()
            .expect("PowerShell deve estar disponível no runner Windows.");
        assert!(
            output.status.success(),
            "O script passivo do Windows Update contém erro de sintaxe: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[cfg(windows)]
    #[test]
    fn embedded_powershell_script_parses_without_execution() {
        let parser = "$tokens = $null; $errors = $null; [System.Management.Automation.Language.Parser]::ParseInput($env:QBOA_TEST_SCRIPT, [ref]$tokens, [ref]$errors) | Out-Null; if ($errors.Count -gt 0) { $errors | ForEach-Object { Write-Error $_ }; exit 1 }";
        let output = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                parser,
            ])
            .env("QBOA_TEST_SCRIPT", ENABLE_SCRIPT)
            .output()
            .expect("PowerShell deve estar disponível no runner Windows.");
        assert!(
            output.status.success(),
            "O script de recuperação contém erro de sintaxe: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
