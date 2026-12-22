use crate::diagnostics::{DiagnosticMode, DiagnosticResult, DiagnosticStatus};
use crate::diagnostics_store::{
    self, DiagnosticIssue, DiagnosticSystem, ExecutionStatus, StoredDiagnosticReport,
};
use std::fs;
use tauri::{AppHandle, Manager};

fn report_path(app: &AppHandle, report_id: &str) -> Result<std::path::PathBuf, String> {
    if report_id.is_empty()
        || report_id.len() > 80
        || !report_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err("Identificador de laudo inválido.".into());
    }
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Não foi possível localizar a pasta de dados do QBoa: {error}"))?;
    Ok(app_data_dir
        .join("diagnostics")
        .join("reports")
        .join(format!("{report_id}.json")))
}

#[tauri::command]
pub(crate) fn update_complete_diagnostic_report(
    app: AppHandle,
    report_id: String,
    results: Vec<DiagnosticResult>,
    issues: Vec<DiagnosticIssue>,
    system: Option<DiagnosticSystem>,
    execution_status: String,
    duration_ms: Option<u64>,
) -> Result<StoredDiagnosticReport, String> {
    let path = report_path(&app, &report_id)?;
    let metadata = fs::metadata(&path)
        .map_err(|error| format!("Não foi possível consultar o laudo completo: {error}"))?;
    if metadata.len() > 4 * 1024 * 1024 {
        return Err("O laudo completo excede o tamanho máximo permitido.".into());
    }
    let bytes = fs::read(&path)
        .map_err(|error| format!("Não foi possível carregar o laudo completo: {error}"))?;
    let mut report: StoredDiagnosticReport = serde_json::from_slice(&bytes)
        .map_err(|error| format!("O laudo completo está inválido: {error}"))?;
    if report.mode != DiagnosticMode::Complete {
        return Err("O laudo informado não é de um diagnóstico completo.".into());
    }

    if results.len() > 128 {
        return Err("O laudo excede o limite de categorias de resultado.".into());
    }
    if issues.len() > 2048 {
        return Err("O laudo excede o limite de ocorrências registradas.".into());
    }
    let requested_status = match execution_status.as_str() {
        "running" => ExecutionStatus::Running,
        "completed" => ExecutionStatus::Completed,
        "partial" => ExecutionStatus::Partial,
        "cancelled" => ExecutionStatus::Cancelled,
        "failed" => ExecutionStatus::Failed,
        _ => return Err("Estado de execução do laudo inválido.".into()),
    };
    let resolved_status = resolve_execution_status(requested_status, &results);
    report.results = results;
    report.issues = issues;
    if let Some(system) = system {
        report.system = system;
    }
    report.execution_status = resolved_status;
    if matches!(&report.execution_status, ExecutionStatus::Running) {
        report.finished_at = None;
        report.duration_ms = None;
    } else {
        report.finished_at = Some(crate::storage_diagnostic::timestamp_now());
        report.duration_ms = duration_ms;
    }
    diagnostics_store::save(
        &app.path().app_data_dir().map_err(|error| {
            format!("Não foi possível localizar a pasta de dados do QBoa: {error}")
        })?,
        &report,
    )?;
    Ok(report)
}

fn resolve_execution_status(
    requested: ExecutionStatus,
    results: &[DiagnosticResult],
) -> ExecutionStatus {
    // O cliente não pode declarar sucesso quando nenhuma categoria foi produzida
    // ou quando uma das etapas previstas terminou sem dados disponíveis.
    match requested {
        ExecutionStatus::Completed if results.is_empty() => ExecutionStatus::Failed,
        ExecutionStatus::Completed
            if results
                .iter()
                .any(|result| result.status == DiagnosticStatus::Indisponivel) =>
        {
            ExecutionStatus::Partial
        }
        status => status,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::DiagnosticCategory;

    fn result(status: DiagnosticStatus) -> DiagnosticResult {
        DiagnosticResult {
            category: DiagnosticCategory::Sistema,
            status,
            evidence: vec!["resultado de teste".into()],
            source: vec!["teste".into()],
        }
    }

    #[test]
    fn completed_report_is_downgraded_when_a_required_result_is_unavailable() {
        assert!(matches!(
            resolve_execution_status(
                ExecutionStatus::Completed,
                &[
                    result(DiagnosticStatus::Informativo),
                    result(DiagnosticStatus::Indisponivel)
                ]
            ),
            ExecutionStatus::Partial
        ));
    }

    #[test]
    fn empty_completed_report_is_failed() {
        assert!(matches!(
            resolve_execution_status(ExecutionStatus::Completed, &[]),
            ExecutionStatus::Failed
        ));
    }

    #[test]
    fn completed_report_with_available_results_stays_completed() {
        assert!(matches!(
            resolve_execution_status(
                ExecutionStatus::Completed,
                &[
                    result(DiagnosticStatus::Informativo),
                    result(DiagnosticStatus::Falha)
                ]
            ),
            ExecutionStatus::Completed
        ));
    }

    #[test]
    fn cancellation_is_not_reclassified() {
        assert!(matches!(
            resolve_execution_status(
                ExecutionStatus::Cancelled,
                &[result(DiagnosticStatus::Indisponivel)]
            ),
            ExecutionStatus::Cancelled
        ));
    }
}
