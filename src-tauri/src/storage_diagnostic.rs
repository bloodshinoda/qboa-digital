use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const STORAGE_REPORT_SCHEMA_VERSION: u32 = 1;
const MAX_STORED_STORAGE_REPORT_BYTES: u64 = 4 * 1024 * 1024;
static NEXT_STORAGE_REPORT_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DiskClass {
    NotebookHdd,
    DesktopHdd,
    SataSsd,
    Nvme,
    Usb,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Recommendation {
    Ok,
    Inconclusivo,
    Revisar,
    Reparar,
    Trocar,
}

impl Recommendation {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Revisar => "Revisar",
            Self::Reparar => "Reparar",
            Self::Trocar => "Trocar",
            Self::Inconclusivo => "Inconclusivo",
        }
    }
    fn severity(self) -> u8 {
        match self {
            Self::Ok => 0,
            Self::Inconclusivo => 1,
            Self::Revisar => 2,
            Self::Reparar => 3,
            Self::Trocar => 4,
        }
    }
    fn worst(self, other: Self) -> Self {
        if self.severity() >= other.severity() {
            self
        } else {
            other
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MeasurementKind {
    SeqSmallWrite,
    SeqSmallRead,
    SeqLargeWrite,
    SeqLargeRead,
    RandomSmallWrite,
    RandomSmallRead,
    RandomLargeWrite,
    RandomLargeRead,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Measurement {
    pub kind: MeasurementKind,
    pub value: Option<f64>,
    pub unit: String,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SmartCollectionState {
    NotChecked,
    NotAttempted,
    NotExposed,
    CollectionError,
    Available,
    Parsed,
    ParseError,
    Matched,
    NoMatchingInstance,
    QueryError,
    ProviderUnavailable,
    AttributeNotReported,
    Unknown,
}

impl<'de> Deserialize<'de> for SmartCollectionState {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Ok(match value.as_str() {
            "not_checked" => Self::NotChecked,
            "not_attempted" => Self::NotAttempted,
            "not_exposed" => Self::NotExposed,
            "collection_error" => Self::CollectionError,
            "available" => Self::Available,
            "parsed" => Self::Parsed,
            "parse_error" => Self::ParseError,
            "matched" => Self::Matched,
            "no_matching_instance" => Self::NoMatchingInstance,
            "query_error" => Self::QueryError,
            "provider_unavailable" => Self::ProviderUnavailable,
            "attribute_not_reported" => Self::AttributeNotReported,
            _ => Self::Unknown,
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Default)]
pub(crate) struct SmartSectorAttributeStatus {
    #[serde(default)]
    pub reallocated: Option<SmartCollectionState>,
    #[serde(default)]
    pub pending: Option<SmartCollectionState>,
    #[serde(default)]
    pub uncorrectable: Option<SmartCollectionState>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Default)]
pub(crate) struct SmartCollectionStatus {
    #[serde(default)]
    pub failure_predict_data: Option<SmartCollectionState>,
    #[serde(default)]
    pub failure_predict_thresholds: Option<SmartCollectionState>,
    #[serde(default)]
    pub failure_predict_status: Option<SmartCollectionState>,
    #[serde(default)]
    pub storage_reliability_counter: Option<SmartCollectionState>,
    #[serde(default)]
    pub instance_match: Option<SmartCollectionState>,
    #[serde(default)]
    pub attributes_parse: Option<SmartCollectionState>,
    #[serde(default)]
    pub sector_attributes: Option<SmartSectorAttributeStatus>,
    #[serde(default)]
    pub nvme_health_log: Option<SmartCollectionState>,
    #[serde(default)]
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Default)]
pub(crate) struct NvmeSmartHealth {
    #[serde(default)]
    pub critical_warning: Option<u8>,
    #[serde(default)]
    pub temperature_c: Option<f64>,
    #[serde(default)]
    pub available_spare_percent: Option<u8>,
    #[serde(default)]
    pub available_spare_threshold_percent: Option<u8>,
    #[serde(default)]
    pub percentage_used: Option<u8>,
    #[serde(default)]
    pub data_units_read: Option<String>,
    #[serde(default)]
    pub data_units_written: Option<String>,
    #[serde(default)]
    pub host_read_commands: Option<String>,
    #[serde(default)]
    pub host_write_commands: Option<String>,
    #[serde(default)]
    pub controller_busy_minutes: Option<String>,
    #[serde(default)]
    pub power_cycles: Option<String>,
    #[serde(default)]
    pub power_on_hours: Option<String>,
    #[serde(default)]
    pub unsafe_shutdowns: Option<String>,
    #[serde(default)]
    pub media_and_data_integrity_errors: Option<String>,
    #[serde(default)]
    pub error_information_log_entries: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Default)]
pub(crate) struct SmartData {
    #[serde(default)]
    pub collection_status: Option<SmartCollectionStatus>,
    #[serde(default)]
    pub nvme_health: Option<NvmeSmartHealth>,
    pub usable: bool,
    pub predicted_failure: Option<bool>,
    pub reallocated: Option<u64>,
    pub pending: Option<u64>,
    pub uncorrectable: Option<u64>,
    pub interface_crc_before: Option<u64>,
    pub interface_crc_after: Option<u64>,
    pub wear_percent: Option<f64>,
    pub wear_limit_percent: Option<f64>,
    pub temperature_c: Option<f64>,
    pub pio_mode: Option<bool>,
    pub slow_sata_link: Option<bool>,
    #[serde(default)]
    pub usb_slow: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct StorageReport {
    pub disk_id: String,
    pub class: DiskClass,
    pub measurements: Vec<Measurement>,
    pub smart: SmartData,
    pub recommendation: Recommendation,
    pub reasons: Vec<String>,
    pub execution_status: String,
    pub space_available: bool,
}

fn storage_reports_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("diagnostics").join("storage-reports")
}

pub(crate) fn timestamp_now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = (seconds / 86_400) as i64;
    let day_seconds = seconds % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += if month <= 2 { 1 } else { 0 };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        day_seconds / 3600,
        (day_seconds % 3600) / 60,
        day_seconds % 60
    )
}

fn safe_storage_report_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

pub(crate) fn persist_report(
    app_data_dir: &Path,
    report: &mut serde_json::Value,
    started_at: String,
) -> Result<(), String> {
    let object = report
        .as_object_mut()
        .ok_or_else(|| "O laudo de armazenamento precisa ser um objeto JSON.".to_string())?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let counter = NEXT_STORAGE_REPORT_ID.fetch_add(1, Ordering::Relaxed);
    let report_id = format!(
        "storage-{nanos:032x}-{:08x}-{counter:08x}",
        std::process::id()
    );
    if !safe_storage_report_id(&report_id) {
        return Err("Não foi possível gerar o identificador do laudo de armazenamento.".into());
    }
    object.insert(
        "schema_version".into(),
        serde_json::json!(STORAGE_REPORT_SCHEMA_VERSION),
    );
    object.insert("report_id".into(), serde_json::json!(report_id));
    object.insert("started_at".into(), serde_json::json!(started_at));
    object.insert("finished_at".into(), serde_json::json!(timestamp_now()));

    let directory = storage_reports_dir(app_data_dir);
    fs::create_dir_all(&directory)
        .map_err(|error| format!("Não foi possível criar o histórico de armazenamento: {error}"))?;
    let destination = directory.join(format!("{}.json", report_id));
    let temporary = directory.join(format!(".{}.tmp", report_id));
    let bytes = serde_json::to_vec_pretty(report).map_err(|error| {
        format!("Não foi possível serializar o laudo de armazenamento: {error}")
    })?;
    let write_result = (|| -> Result<(), String> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| {
                format!("Não foi possível criar o arquivo temporário do laudo: {error}")
            })?;
        file.write_all(&bytes)
            .map_err(|error| format!("Falha ao gravar laudo de armazenamento: {error}"))?;
        file.flush()
            .map_err(|error| format!("Falha ao descarregar laudo de armazenamento: {error}"))?;
        file.sync_all()
            .map_err(|error| format!("Falha ao sincronizar laudo de armazenamento: {error}"))?;
        fs::rename(&temporary, &destination).map_err(|error| {
            format!("Não foi possível finalizar o laudo de armazenamento: {error}")
        })?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    write_result
}

pub(crate) fn load_stored_reports(app_data_dir: &Path) -> Result<serde_json::Value, String> {
    let directory = storage_reports_dir(app_data_dir);
    if !directory.exists() {
        return Ok(serde_json::Value::Array(Vec::new()));
    }
    let entries = fs::read_dir(&directory).map_err(|error| {
        format!("Não foi possível listar o histórico de armazenamento: {error}")
    })?;
    let mut reports = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let metadata = match fs::metadata(&path) {
            Ok(metadata) if metadata.len() <= MAX_STORED_STORAGE_REPORT_BYTES => metadata,
            _ => continue,
        };
        let _ = metadata;
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        let report: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(report) => report,
            Err(_) => continue,
        };
        let report_id = report
            .get("report_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let schema = report
            .get("schema_version")
            .and_then(serde_json::Value::as_u64);
        if !safe_storage_report_id(report_id)
            || schema != Some(STORAGE_REPORT_SCHEMA_VERSION as u64)
        {
            continue;
        }
        reports.push(report);
    }
    reports.sort_by(|left, right| {
        let left_time = left
            .get("started_at")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let right_time = right
            .get("started_at")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        right_time.cmp(left_time)
    });
    Ok(serde_json::Value::Array(reports))
}

fn smart_sector_status(smart: &SmartData, field: &str) -> Option<SmartCollectionState> {
    let statuses = smart
        .collection_status
        .as_ref()?
        .sector_attributes
        .as_ref()?;
    match field {
        "reallocated" => statuses.reallocated,
        "pending" => statuses.pending,
        "uncorrectable" => statuses.uncorrectable,
        _ => None,
    }
}

fn smart_sector_reason(status: Option<SmartCollectionState>, label: &str) -> String {
    match status {
        Some(SmartCollectionState::ProviderUnavailable) => {
            format!("O provedor SMART não expôs o atributo de setores {label}.")
        }
        Some(SmartCollectionState::CollectionError) => {
            format!("Falha ao coletar o atributo SMART de setores {label}.")
        }
        Some(SmartCollectionState::ParseError) => {
            format!("Falha ao interpretar o atributo SMART de setores {label}.")
        }
        Some(SmartCollectionState::AttributeNotReported) => {
            format!("O dispositivo não reportou o atributo SMART de setores {label}.")
        }
        Some(SmartCollectionState::Available) => format!(
            "O atributo SMART de setores {label} foi coletado, mas não trouxe uma contagem válida."
        ),
        Some(SmartCollectionState::NotAttempted) => {
            format!("A coleta do atributo SMART de setores {label} não foi executada.")
        }
        Some(SmartCollectionState::NotChecked | SmartCollectionState::NotAttempted) => {
            format!("A coleta do atributo SMART de setores {label} não foi executada.")
        }
        Some(SmartCollectionState::NotExposed | SmartCollectionState::ProviderUnavailable) => {
            format!("O provedor SMART não expôs o atributo de setores {label}.")
        }
        Some(SmartCollectionState::Parsed | SmartCollectionState::Matched) => {
            format!(
                "O SMART foi interpretado, mas não há uma contagem válida para setores {label}."
            )
        }
        Some(SmartCollectionState::NoMatchingInstance | SmartCollectionState::QueryError) => {
            format!(
                "Não foi possível associar a consulta SMART ao dispositivo para setores {label}."
            )
        }
        Some(SmartCollectionState::Unknown) => {
            format!("Estado SMART de setores {label} não reconhecido.")
        }
        None => {
            format!("Contagem SMART de setores {label} indisponível ou ausente em laudo legado.")
        }
    }
}

fn threshold(class: DiskClass) -> Option<(f64, f64)> {
    match class {
        DiskClass::NotebookHdd => Some((60.0, 40.0)),
        DiskClass::DesktopHdd => Some((120.0, 70.0)),
        DiskClass::SataSsd => Some((400.0, 150.0)),
        DiskClass::Nvme => Some((1500.0, 400.0)),
        DiskClass::Usb | DiskClass::Unknown => None,
    }
}

fn value(report: &StorageReport, kind: MeasurementKind) -> Option<f64> {
    report
        .measurements
        .iter()
        .find(|measurement| measurement.kind == kind)
        .and_then(|measurement| measurement.value)
        .filter(|value| value.is_finite() && *value >= 0.0)
}

pub(crate) fn evaluate(report: &mut StorageReport) {
    let mut recommendation = Recommendation::Inconclusivo;
    let mut reasons = Vec::new();
    let pio_mode = report.smart.pio_mode == Some(true);
    let slow_sata_link = report.smart.slow_sata_link == Some(true);

    if !report.space_available {
        reasons.push(
            "Espaço livre insuficiente para iniciar o teste; nenhuma velocidade foi presumida."
                .into(),
        );
    } else if report.class == DiskClass::Unknown {
        reasons.push(
            "Classe do disco não identificada pelo barramento; desempenho inconclusivo.".into(),
        );
    } else {
        let read = value(report, MeasurementKind::SeqLargeRead);
        let write = value(report, MeasurementKind::SeqLargeWrite);
        if report.class != DiskClass::Usb {
            if pio_mode || slow_sata_link {
                recommendation = Recommendation::Reparar;
                reasons.push(
                    "A condição do link/controlador impede usar a velocidade como motivo de troca."
                        .into(),
                );
            } else if let (Some((good, replace_floor)), Some(read), Some(write)) =
                (threshold(report.class), read, write)
            {
                let read_bad = read < good;
                let write_bad = write < good;
                if read_bad && write_bad && read < replace_floor && write < replace_floor {
                    recommendation = Recommendation::Revisar;
                    reasons.push("Leitura e escrita sequenciais grandes ficaram muito abaixo da faixa da classe; desempenho isolado não comprova falha física.".into());
                } else if read_bad || write_bad {
                    recommendation = Recommendation::Revisar;
                    reasons.push(format!("Desempenho sequencial divergente ou abaixo da faixa da classe (leitura: {read:.1} MB/s; escrita: {write:.1} MB/s)."));
                } else {
                    recommendation = Recommendation::Ok;
                    reasons.push("Leitura e escrita sequenciais grandes atingiram a faixa esperada da classe.".into());
                }
            } else {
                reasons.push("Medições sequenciais grandes incompletas; avaliação de velocidade inconclusiva.".into());
            }
        } else {
            recommendation = Recommendation::Revisar;
            reasons.push(
                "Disco conectado por USB: desempenho não é usado para condenar o disco.".into(),
            );
            if report.smart.usb_slow {
                reasons.push("USB lento: revisar cabo ou gabinete.".into());
            }
        }
    }

    let crc_increased = matches!(
        (
            report.smart.interface_crc_before,
            report.smart.interface_crc_after
        ),
        (Some(before), Some(after)) if after > before
    );

    if pio_mode || slow_sata_link || crc_increased {
        // Problemas de interface/transporte não devem condenar o disco pela velocidade.
        // SMART crítico abaixo ainda pode elevar a recomendação para Trocar.
        if recommendation == Recommendation::Trocar {
            recommendation = Recommendation::Reparar;
        } else {
            recommendation = recommendation.worst(Recommendation::Reparar);
        }
        if pio_mode {
            reasons.push("Modo PIO detectado: revisar cabo, porta ou driver.".into());
        }
        if slow_sata_link {
            reasons.push("Link SATA lento: revisar cabo, porta ou driver.".into());
        }
    }
    if report.class == DiskClass::Usb && report.smart.usb_slow {
        recommendation = recommendation.worst(Recommendation::Revisar);
    }

    if report.smart.usable {
        let mut smart_core_complete = true;
        if report.smart.predicted_failure == Some(true) {
            recommendation = recommendation.worst(Recommendation::Trocar);
            reasons.push("O provedor SMART sinalizou previsão de falha do dispositivo.".into());
        }
        if report.class == DiskClass::Nvme {
            if let Some(health) = report.smart.nvme_health.as_ref() {
                let mut native_data_present = false;
                if let Some(warning) = health.critical_warning {
                    native_data_present = true;
                    if warning & 0x0c != 0 {
                        recommendation = recommendation.worst(Recommendation::Trocar);
                        reasons.push("SMART NVMe sinalizou degradação de confiabilidade ou mídia em somente leitura.".into());
                    } else if warning != 0 {
                        recommendation = recommendation.worst(Recommendation::Revisar);
                        reasons.push(format!("SMART NVMe sinalizou aviso crítico (0x{warning:02X}); verificar temperatura, reserva ou condição do controlador."));
                    }
                }
                if let (Some(spare), Some(limit)) = (
                    health.available_spare_percent,
                    health.available_spare_threshold_percent,
                ) {
                    native_data_present = true;
                    if spare <= limit {
                        recommendation = recommendation.worst(Recommendation::Revisar);
                        reasons.push(format!("Reserva disponível NVMe ({spare}%) atingiu ou ficou abaixo do limite informado ({limit}%)."));
                    }
                }
                if let Some(used) = health.percentage_used {
                    native_data_present = true;
                    if used >= 100 {
                        recommendation = recommendation.worst(Recommendation::Revisar);
                        reasons.push(format!("Indicador de desgaste NVMe atingiu {used}% da vida útil estimada; avaliar substituição preventiva."));
                    }
                }
                if let Some(errors) = health
                    .media_and_data_integrity_errors
                    .as_deref()
                    .and_then(|value| value.parse::<u128>().ok())
                {
                    native_data_present = true;
                    if errors > 0 {
                        recommendation = recommendation.worst(Recommendation::Revisar);
                        reasons.push(format!(
                            "SMART NVMe registra {errors} erros de mídia e integridade de dados."
                        ));
                    }
                }
                native_data_present |= health.temperature_c.is_some()
                    || health.data_units_read.is_some()
                    || health.data_units_written.is_some()
                    || health.host_read_commands.is_some()
                    || health.host_write_commands.is_some()
                    || health.controller_busy_minutes.is_some()
                    || health.power_cycles.is_some()
                    || health.power_on_hours.is_some()
                    || health.unsafe_shutdowns.is_some()
                    || health.error_information_log_entries.is_some();
                if !native_data_present {
                    smart_core_complete = false;
                    reasons.push("Log SMART/Health NVMe disponível, mas sem campos interpretáveis para avaliar a saúde.".into());
                }
            } else {
                smart_core_complete = false;
                reasons.push(
                    "SMART NVMe nativo indisponível; não foram presumidos contadores ATA.".into(),
                );
            }
        } else {
            for (label, count) in [
                ("realocados", report.smart.reallocated),
                ("pendentes", report.smart.pending),
                ("incorrigíveis", report.smart.uncorrectable),
            ] {
                if count.unwrap_or(0) > 0 {
                    recommendation = recommendation.worst(Recommendation::Trocar);
                    reasons.push(format!("SMART informa {count:?} setores {label}."));
                } else if count.is_none() {
                    smart_core_complete = false;
                    reasons.push(smart_sector_reason(
                        smart_sector_status(
                            &report.smart,
                            match label {
                                "realocados" => "reallocated",
                                "pendentes" => "pending",
                                _ => "uncorrectable",
                            },
                        ),
                        label,
                    ));
                }
            }
            if crc_increased {
                reasons.push(
                    "Contador CRC da interface aumentou durante o teste; revisar cabo ou porta."
                        .into(),
                );
            }
            if let (Some(wear), Some(limit)) =
                (report.smart.wear_percent, report.smart.wear_limit_percent)
            {
                if wear.is_finite() && limit.is_finite() && wear >= limit {
                    recommendation = recommendation.worst(Recommendation::Trocar);
                    reasons.push(
                        "Desgaste atingiu ou ultrapassou o limite informado pelo disco.".into(),
                    );
                }
            } else {
                if report.smart.wear_percent.is_some() || report.smart.wear_limit_percent.is_some()
                {
                    smart_core_complete = false;
                }
                reasons.push("Dados de desgaste SMART incompletos.".into());
            }
            if report.smart.temperature_c.is_none() {
                reasons.push("Temperatura SMART indisponível; não foi presumida como zero.".into());
            }
        }
        if recommendation == Recommendation::Ok && !smart_core_complete {
            recommendation = Recommendation::Inconclusivo;
            reasons.push(
                "A velocidade está dentro da faixa, mas os dados SMART críticos estão incompletos."
                    .into(),
            );
        }
    } else {
        if recommendation == Recommendation::Ok {
            recommendation = Recommendation::Inconclusivo;
        }
        reasons.push("SMART utilizável indisponível; estado SMART inconclusivo.".into());
    }

    report.recommendation = recommendation;
    report.reasons = reasons;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(class: DiskClass, read: Option<f64>, write: Option<f64>) -> StorageReport {
        let mut report = StorageReport {
            disk_id: "fake-disk-0".into(),
            class,
            measurements: vec![
                Measurement {
                    kind: MeasurementKind::SeqLargeRead,
                    value: read,
                    unit: "MB/s".into(),
                },
                Measurement {
                    kind: MeasurementKind::SeqLargeWrite,
                    value: write,
                    unit: "MB/s".into(),
                },
            ],
            smart: SmartData {
                usable: true,
                reallocated: Some(0),
                pending: Some(0),
                uncorrectable: Some(0),
                interface_crc_before: Some(0),
                interface_crc_after: Some(0),
                wear_percent: Some(1.0),
                wear_limit_percent: Some(100.0),
                temperature_c: Some(35.0),
                ..SmartData::default()
            },
            recommendation: Recommendation::Inconclusivo,
            reasons: vec![],
            execution_status: "completed".into(),
            space_available: true,
        };
        evaluate(&mut report);
        report
    }

    #[test]
    fn notebook_hdd_100_mbps_is_ok() {
        assert_eq!(
            sample(DiskClass::NotebookHdd, Some(100.0), Some(100.0)).recommendation,
            Recommendation::Ok
        );
    }
    #[test]
    fn usb_slow_never_means_replace() {
        let mut report = sample(DiskClass::Usb, Some(1.0), Some(1.0));
        report.smart.usb_slow = true;
        evaluate(&mut report);
        assert_ne!(report.recommendation, Recommendation::Trocar);
    }
    #[test]
    fn unknown_class_is_inconclusive() {
        assert_eq!(
            sample(DiskClass::Unknown, Some(5000.0), Some(5000.0)).recommendation,
            Recommendation::Inconclusivo
        );
    }
    #[test]
    fn two_very_slow_sequences_without_smart_failure_only_request_review() {
        let report = sample(DiskClass::SataSsd, Some(87.02), Some(4.67));
        assert_eq!(report.recommendation, Recommendation::Revisar);
        assert!(!report
            .reasons
            .iter()
            .any(|reason| reason.contains("piso de troca")));
    }

    #[test]
    fn nvme_native_reliability_warning_recommends_replacement() {
        let mut report = sample(DiskClass::Nvme, Some(3000.0), Some(3000.0));
        report.smart.nvme_health = Some(NvmeSmartHealth {
            critical_warning: Some(0x04),
            ..NvmeSmartHealth::default()
        });
        evaluate(&mut report);
        assert_eq!(report.recommendation, Recommendation::Trocar);
    }

    #[test]
    fn nvme_native_media_errors_request_review_not_automatic_replacement() {
        let mut report = sample(DiskClass::Nvme, Some(3000.0), Some(3000.0));
        report.smart.nvme_health = Some(NvmeSmartHealth {
            critical_warning: Some(0),
            available_spare_percent: Some(95),
            available_spare_threshold_percent: Some(10),
            percentage_used: Some(23),
            media_and_data_integrity_errors: Some("2".into()),
            ..NvmeSmartHealth::default()
        });
        evaluate(&mut report);
        assert_eq!(report.recommendation, Recommendation::Revisar);
    }

    #[test]
    fn nvme_native_endurance_at_one_hundred_percent_requests_review() {
        let mut report = sample(DiskClass::Nvme, Some(3000.0), Some(3000.0));
        report.smart.nvme_health = Some(NvmeSmartHealth {
            critical_warning: Some(0),
            percentage_used: Some(100),
            ..NvmeSmartHealth::default()
        });
        evaluate(&mut report);
        assert_eq!(report.recommendation, Recommendation::Revisar);
    }

    #[test]
    fn nvme_does_not_use_missing_ata_sector_attributes_as_incomplete_smart() {
        let mut report = sample(DiskClass::Nvme, Some(3000.0), Some(3000.0));
        report.smart.nvme_health = Some(NvmeSmartHealth {
            critical_warning: Some(0),
            available_spare_percent: Some(99),
            available_spare_threshold_percent: Some(10),
            percentage_used: Some(12),
            ..NvmeSmartHealth::default()
        });
        evaluate(&mut report);
        assert_eq!(report.recommendation, Recommendation::Ok);
        assert!(!report
            .reasons
            .iter()
            .any(|reason| reason.contains("setores")));
    }

    #[test]
    fn one_slow_sequence_is_not_replace() {
        assert_ne!(
            sample(DiskClass::SataSsd, Some(100.0), Some(500.0)).recommendation,
            Recommendation::Trocar
        );
    }
    #[test]
    fn smart_pending_overrides_good_speed() {
        let mut report = sample(DiskClass::SataSsd, Some(500.0), Some(500.0));
        report.smart.pending = Some(1);
        evaluate(&mut report);
        assert_eq!(report.recommendation, Recommendation::Trocar);
    }
    #[test]
    fn crc_increase_repairs_not_replaces() {
        let mut report = sample(DiskClass::SataSsd, Some(10.0), Some(10.0));
        report.smart.interface_crc_after = Some(1);
        evaluate(&mut report);
        assert_eq!(report.recommendation, Recommendation::Reparar);
    }

    #[test]
    fn smart_prediction_of_failure_overrides_good_speed() {
        let mut report = sample(DiskClass::Nvme, Some(3000.0), Some(3000.0));
        report.smart.predicted_failure = Some(true);
        evaluate(&mut report);
        assert_eq!(report.recommendation, Recommendation::Trocar);
    }

    #[test]
    fn unavailable_smart_prevents_ok_verdict() {
        let mut report = sample(DiskClass::SataSsd, Some(500.0), Some(500.0));
        report.smart.usable = false;
        evaluate(&mut report);
        assert_eq!(report.recommendation, Recommendation::Inconclusivo);
    }

    #[test]
    fn missing_space_ignores_speed_but_keeps_smart_findings() {
        let mut report = sample(DiskClass::SataSsd, Some(1.0), Some(1.0));
        report.space_available = false;
        report.smart.pending = Some(1);
        evaluate(&mut report);
        assert_eq!(report.recommendation, Recommendation::Trocar);
    }

    #[test]
    fn missing_space_does_not_evaluate_supplied_speed_values() {
        let mut report = sample(DiskClass::SataSsd, Some(1.0), Some(1.0));
        report.space_available = false;
        evaluate(&mut report);
        assert_eq!(report.recommendation, Recommendation::Inconclusivo);
    }

    #[test]
    fn smart_collection_status_deserializes_sector_reasons() {
        let smart: SmartData = serde_json::from_value(serde_json::json!({
            "usable": true,
            "collection_status": {
                "failure_predict_data": "available",
                "failure_predict_thresholds": "not_exposed",
                "failure_predict_status": "available",
                "storage_reliability_counter": "available",
                "instance_match": "matched",
                "attributes_parse": "parsed",
                "sector_attributes": {
                    "reallocated": "attribute_not_reported",
                    "pending": "provider_unavailable",
                    "uncorrectable": "collection_error"
                },
                "errors": []
            }
        }))
        .expect("SMART collection status must deserialize");

        assert_eq!(
            smart_sector_status(&smart, "reallocated"),
            Some(SmartCollectionState::AttributeNotReported)
        );
        assert_eq!(
            smart_sector_status(&smart, "pending"),
            Some(SmartCollectionState::ProviderUnavailable)
        );
        assert_eq!(
            smart_sector_status(&smart, "uncorrectable"),
            Some(SmartCollectionState::CollectionError)
        );
    }

    #[test]
    fn smart_collection_state_accepts_initial_and_future_values() {
        let initial: SmartCollectionState =
            serde_json::from_str("\"not_checked\"").expect("initial state must deserialize");
        let future: SmartCollectionState = serde_json::from_str("\"future_provider_state\"")
            .expect("unknown future state must deserialize safely");

        assert_eq!(initial, SmartCollectionState::NotChecked);
        assert_eq!(future, SmartCollectionState::Unknown);
    }

    #[test]
    fn smart_collection_status_round_trips_through_json() {
        let smart = SmartData {
            usable: true,
            collection_status: Some(SmartCollectionStatus {
                failure_predict_data: Some(SmartCollectionState::Available),
                failure_predict_thresholds: Some(SmartCollectionState::NotExposed),
                failure_predict_status: Some(SmartCollectionState::Available),
                storage_reliability_counter: Some(SmartCollectionState::Available),
                instance_match: Some(SmartCollectionState::Matched),
                attributes_parse: Some(SmartCollectionState::Parsed),
                sector_attributes: Some(SmartSectorAttributeStatus {
                    reallocated: Some(SmartCollectionState::AttributeNotReported),
                    pending: Some(SmartCollectionState::ProviderUnavailable),
                    uncorrectable: Some(SmartCollectionState::CollectionError),
                }),
                nvme_health_log: None,
                errors: vec!["fixture error".into()],
            }),
            ..SmartData::default()
        };

        let value = serde_json::to_value(&smart).expect("SMART status must serialize");
        assert_eq!(
            value["collection_status"]["sector_attributes"]["pending"],
            "provider_unavailable"
        );
        let restored: SmartData = serde_json::from_value(value)
            .expect("SMART status must deserialize after serialization");
        assert_eq!(restored, smart);
    }

    #[test]
    fn evaluation_explains_why_smart_sector_count_is_missing() {
        let mut report = sample(DiskClass::SataSsd, Some(500.0), Some(500.0));
        report.smart.pending = None;
        report.smart.collection_status = Some(SmartCollectionStatus {
            sector_attributes: Some(SmartSectorAttributeStatus {
                pending: Some(SmartCollectionState::ProviderUnavailable),
                ..SmartSectorAttributeStatus::default()
            }),
            ..SmartCollectionStatus::default()
        });
        evaluate(&mut report);

        assert!(report
            .reasons
            .iter()
            .any(|reason| reason.contains("provedor SMART não expôs")));
        assert_eq!(report.recommendation, Recommendation::Inconclusivo);
    }

    #[test]
    fn legacy_smart_report_without_collection_status_remains_compatible() {
        let smart: SmartData = serde_json::from_value(serde_json::json!({
            "usable": true,
            "reallocated": null,
            "pending": null,
            "uncorrectable": null
        }))
        .expect("legacy SMART report must deserialize");

        assert!(smart.collection_status.is_none());
        assert!(smart_sector_status(&smart, "pending").is_none());
        assert!(smart_sector_reason(None, "pendentes").contains("laudo legado"));
    }

    #[test]
    fn nvme_native_health_log_deserializes_and_round_trips_without_ata_attributes() {
        let smart: SmartData = serde_json::from_value(serde_json::json!({
            "usable": true,
            "nvme_health": {
                "critical_warning": 4,
                "temperature_c": 29.9,
                "available_spare_percent": 95,
                "available_spare_threshold_percent": 10,
                "percentage_used": 23,
                "data_units_written": "52",
                "media_and_data_integrity_errors": "2"
            },
            "collection_status": {
                "nvme_health_log": "parsed"
            },
            "attributes": [],
            "reliability_metrics": []
        }))
        .expect("native NVMe SMART data must deserialize");

        let health = smart
            .nvme_health
            .as_ref()
            .expect("NVMe health log must be retained");
        assert_eq!(health.critical_warning, Some(4));
        assert_eq!(health.available_spare_percent, Some(95));
        assert_eq!(health.percentage_used, Some(23));
        assert_eq!(health.data_units_written.as_deref(), Some("52"));
        assert_eq!(health.media_and_data_integrity_errors.as_deref(), Some("2"));
        assert_eq!(
            smart
                .collection_status
                .as_ref()
                .and_then(|status| status.nvme_health_log),
            Some(SmartCollectionState::Parsed)
        );

        let encoded = serde_json::to_value(&smart).expect("NVMe health log must serialize");
        let restored: SmartData = serde_json::from_value(encoded)
            .expect("NVMe health log must survive a JSON round trip");
        assert_eq!(restored, smart);
    }

    #[test]
    fn legacy_smart_report_without_nvme_health_remains_compatible() {
        let smart: SmartData = serde_json::from_value(serde_json::json!({
            "usable": true,
            "reallocated": 0,
            "pending": 0,
            "uncorrectable": 0
        }))
        .expect("legacy SATA/HDD SMART report must remain compatible");
        assert!(smart.nvme_health.is_none());
    }

    #[test]
    fn missing_speed_is_not_zero() {
        assert_eq!(
            sample(DiskClass::Nvme, None, None).recommendation,
            Recommendation::Inconclusivo
        );
    }
}
