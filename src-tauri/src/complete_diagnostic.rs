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
    let results = normalize_diagnostic_results(results);
    let issues = normalize_diagnostic_issues(issues);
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

fn normalize_diagnostic_results(results: Vec<DiagnosticResult>) -> Vec<DiagnosticResult> {
    let mut normalized: Vec<DiagnosticResult> = Vec::with_capacity(results.len());
    for incoming in results {
        if let Some(existing) = normalized
            .iter_mut()
            .find(|existing| existing.category == incoming.category)
        {
            if diagnostic_status_priority(incoming.status)
                > diagnostic_status_priority(existing.status)
            {
                existing.status = incoming.status;
            }
            for evidence in incoming.evidence {
                if !existing.evidence.contains(&evidence) {
                    existing.evidence.push(evidence);
                }
            }
            for source in incoming.source {
                if !existing.source.contains(&source) {
                    existing.source.push(source);
                }
            }
        } else {
            normalized.push(incoming);
        }
    }
    normalized
}

fn diagnostic_status_priority(status: DiagnosticStatus) -> u8 {
    match status {
        DiagnosticStatus::Ok => 0,
        DiagnosticStatus::Informativo => 1,
        DiagnosticStatus::Indisponivel => 2,
        DiagnosticStatus::Atencao => 3,
        DiagnosticStatus::Falha => 4,
    }
}

fn normalize_diagnostic_issues(issues: Vec<DiagnosticIssue>) -> Vec<DiagnosticIssue> {
    let mut normalized: Vec<DiagnosticIssue> = Vec::with_capacity(issues.len());
    for incoming in issues {
        let duplicate = normalized.iter().any(|existing| {
            existing.component == incoming.component
                && existing.code == incoming.code
                && existing.message == incoming.message
        });
        if !duplicate {
            normalized.push(incoming);
        }
    }
    normalized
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
    fn duplicate_categories_are_composed_with_highest_severity_and_unique_evidence() {
        let normalized = normalize_diagnostic_results(vec![
            DiagnosticResult {
                category: DiagnosticCategory::Sistema,
                status: DiagnosticStatus::Informativo,
                evidence: vec!["Windows".into(), "Build 1".into()],
                source: vec!["CIM".into()],
            },
            DiagnosticResult {
                category: DiagnosticCategory::Sistema,
                status: DiagnosticStatus::Atencao,
                evidence: vec!["Build 1".into(), "Aviso".into()],
                source: vec!["CIM".into(), "Registro".into()],
            },
        ]);
        assert_eq!(normalized.len(), 1);
        assert_eq!(normalized[0].status, DiagnosticStatus::Atencao);
        assert_eq!(normalized[0].evidence, vec!["Windows", "Build 1", "Aviso"]);
        assert_eq!(normalized[0].source, vec!["CIM", "Registro"]);
    }

    #[test]
    fn duplicate_issues_are_collapsed_without_hiding_distinct_messages() {
        let issue = || DiagnosticIssue {
            severity: "warning".into(),
            component: "cpu".into(),
            code: "sensor_missing".into(),
            message: "Sensor indisponível".into(),
            occurred_at: None,
        };
        let mut other = issue();
        other.message = "Outro aviso".into();
        let normalized = normalize_diagnostic_issues(vec![issue(), issue(), other]);
        assert_eq!(normalized.len(), 2);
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
