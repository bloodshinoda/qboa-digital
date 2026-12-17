//! Coletores nativos do Inventário Técnico Completo.
//!
//! As categorias são coletadas por APIs do Windows e estruturas SMBIOS.
//! Não executa PowerShell, não altera o sistema e não depende de Capacidades.

use crate::technical_inventory::{
    AudioDeviceInfo, AudioDeviceRole, AudioEndpointApoInfo, AudioEnhancementEndpointInfo,
    AudioEnhancementsCategory, AudioPeripheralCategory, BiosInfo, CategoryCollection,
    ComputeApiInfo, CpuArchitecture, CpuCategory, CpuInstructionSet, DeviceKind, DisplayCategory,
    DisplayColorProfile, DisplayColorProfileFormat, DisplayColorProfileScope, DisplayColorProfiles,
    DisplayConnectionState, DisplayInfo, DisplayMode, FirmwareCategory, FirmwareMode,
    GpuAdapterInfo, GpuAdapterKind, GpuCategory, GraphicsApiInfo, InventoryConfidence,
    InventoryIssue, InventorySource, InventoryValueState, IpConfiguration, MachineIdentity,
    MemoryCategory, MemoryFormFactor, MemoryModuleInfo, MemoryTechnology, MotherboardInfo,
    NetworkAdapterInfo, NetworkCategory, NetworkLinkState, Observed, OsArchitecture,
    PnpDeviceState, ProcessorInfo, Sensitive, SensitiveDataKind, SystemCategory, TpmInfo,
    VideoCodecInfo,
};
use std::time::Instant;

#[cfg(target_os = "windows")]
mod windows {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    const RRF_RT_ANY: u32 = 0x0000_FFFF;

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }

    #[repr(C)]
    struct OsVersionInfo {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform_id: u32,
        service_pack: [u16; 128],
        service_pack_major: u16,
        service_pack_minor: u16,
        suite_mask: u16,
        product_type: u8,
        reserved: u8,
    }

    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }

    #[repr(C)]
    struct SystemInfo {
        processor_architecture: u16,
        reserved: u16,
        page_size: u32,
        minimum_application_address: *mut c_void,
        maximum_application_address: *mut c_void,
        active_processor_mask: usize,
        number_of_processors: u32,
        processor_type: u32,
        allocation_granularity: u32,
        processor_level: u16,
        processor_revision: u16,
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateDCW(
            driver: *const u16,
            device: *const u16,
            output: *const u16,
            init_data: *const c_void,
        ) -> isize;
        fn DeleteDC(device_context: isize) -> i32;
        fn GetICMProfileW(device_context: isize, size: *mut u32, filename: *mut u16) -> i32;
        fn EnumICMProfilesW(
            device_context: isize,
            callback: Option<unsafe extern "system" fn(*mut u16, isize) -> i32>,
            parameter: isize,
        ) -> i32;
    }

    #[repr(C)]
    struct NetworkSockAddr {
        family: u16,
    }

    #[repr(C)]
    struct NetworkSockAddrIn {
        family: u16,
        port: u16,
        address: u32,
        zero: [u8; 8],
    }

    #[repr(C)]
    struct NetworkSockAddrIn6 {
        family: u16,
        port: u16,
        flow_info: u32,
        address: [u8; 16],
        scope_id: u32,
    }

    #[repr(C)]
    struct NetworkSocketAddress {
        sockaddr: *mut NetworkSockAddr,
        socklen: i32,
    }

    #[repr(C)]
    struct NetworkUnicastAddress {
        length: u32,
        flags: u32,
        next: *mut NetworkUnicastAddress,
        address: NetworkSocketAddress,
        prefix_origin: u32,
        suffix_origin: u32,
        dad_state: u32,
        valid_lifetime: u32,
        preferred_lifetime: u32,
        lease_lifetime: u32,
        on_link_prefix_length: u8,
    }

    #[repr(C)]
    struct NetworkAddressNode {
        length: u32,
        flags: u32,
        next: *mut NetworkAddressNode,
        address: NetworkSocketAddress,
    }

    #[repr(C)]
    struct NetworkAdapterAddresses {
        length: u32,
        if_index: u32,
        next: *mut NetworkAdapterAddresses,
        adapter_name: *mut i8,
        first_unicast_address: *mut NetworkUnicastAddress,
        first_anycast_address: *mut NetworkAddressNode,
        first_multicast_address: *mut NetworkAddressNode,
        first_dns_server_address: *mut NetworkAddressNode,
        dns_suffix: *mut u16,
        description: *mut u16,
        friendly_name: *mut u16,
        physical_address: [u8; 8],
        physical_address_length: u32,
        flags: u32,
        mtu: u32,
        if_type: u32,
        oper_status: u32,
        ipv6_if_index: u32,
        zone_indices: [u32; 16],
        first_prefix: *mut NetworkAddressNode,
        transmit_link_speed: u64,
        receive_link_speed: u64,
        first_wins_server_address: *mut NetworkAddressNode,
        first_gateway_address: *mut NetworkAddressNode,
        ipv4_metric: u32,
        ipv6_metric: u32,
    }

    #[link(name = "iphlpapi")]
    unsafe extern "system" {
        fn GetAdaptersAddresses(
            family: u32,
            flags: u32,
            reserved: *mut c_void,
            adapter_addresses: *mut NetworkAdapterAddresses,
            size_pointer: *mut u32,
        ) -> u32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemTimeAsFileTime(time: *mut FileTime);
        fn GetModuleHandleW(module_name: *const u16) -> isize;
        fn FileTimeToSystemTime(time: *const FileTime, system_time: *mut SystemTime) -> i32;
        fn GetNativeSystemInfo(info: *mut SystemInfo);
        fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> i32;
        fn GetTickCount64() -> u64;
        fn GetComputerNameExW(name_type: i32, buffer: *mut u16, size: *mut u32) -> i32;
        fn GetUserDefaultUILanguage() -> u16;
        fn LCIDToLocaleName(locale: u32, name: *mut u16, count: i32, flags: u32) -> i32;
        fn GetSystemDefaultLocaleName(name: *mut u16, count: i32) -> i32;
        fn GetSystemFirmwareTable(
            provider: u32,
            table_id: u32,
            buffer: *mut c_void,
            size: u32,
        ) -> u32;
        fn GetFirmwareType(firmware_type: *mut u32) -> i32;
        fn IsProcessorFeaturePresent(feature: u32) -> i32;
        fn LoadLibraryW(filename: *const u16) -> isize;
        fn FreeLibrary(module: isize) -> i32;
        #[link_name = "GetProcAddress"]
        fn get_proc_address(module: isize, name: *const u8) -> *mut c_void;
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(version: *mut OsVersionInfo) -> i32;
    }
    #[link(name = "netapi32")]
    unsafe extern "system" {
        fn NetGetJoinInformation(server: *const u16, name: *mut *mut u16, status: *mut u32) -> u32;
        fn NetApiBufferFree(buffer: *mut c_void) -> u32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(
            key: isize,
            sub_key: *const u16,
            value: *const u16,
            flags: u32,
            value_type: *mut u32,
            data: *mut c_void,
            data_size: *mut u32,
        ) -> i32;
        fn RegOpenKeyExW(
            key: isize,
            sub_key: *const u16,
            options: u32,
            desired_access: u32,
            result: *mut isize,
        ) -> i32;
        fn RegEnumKeyExW(
            key: isize,
            index: u32,
            name: *mut u16,
            name_length: *mut u32,
            reserved: *mut u32,
            class: *mut u16,
            class_length: *mut u32,
            last_write_time: *mut c_void,
        ) -> i32;
        fn RegQueryValueExW(
            key: isize,
            value: *const u16,
            reserved: *mut u32,
            value_type: *mut u32,
            data: *mut u8,
            data_size: *mut u32,
        ) -> i32;
        fn RegEnumValueW(
            key: isize,
            index: u32,
            value_name: *mut u16,
            value_name_length: *mut u32,
            reserved: *mut u32,
            value_type: *mut u32,
            data: *mut u8,
            data_size: *mut u32,
        ) -> i32;
        fn RegCloseKey(key: isize) -> i32;
    }

    fn wide(value: &str) -> Vec<u16> {
        std::ffi::OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    // Categoria 9 — endpoints de áudio (Core Audio / MMDevice).
    //
    // O trabalho COM roda em uma thread própria para não depender do modelo de
    // apartment usado pelo runtime do Tauri. A coleta é somente leitura.
    fn audio_endpoint_state_label(state: u32) -> String {
        match state {
            0x1 => "active".into(),
            0x2 => "disabled".into(),
            0x4 => "not_present".into(),
            0x8 => "unplugged".into(),
            value => format!("unknown (0x{value:08X})"),
        }
    }

    fn audio_endpoint_id(device: &::windows::Win32::Media::Audio::IMMDevice) -> Option<String> {
        use ::windows::Win32::System::Com::CoTaskMemFree;

        let id = unsafe { device.GetId().ok()? };
        let value = unsafe { id.to_string().ok() };
        unsafe {
            CoTaskMemFree(Some(id.0 as *const c_void));
        }
        value.filter(|value| !value.trim().is_empty())
    }

    fn audio_endpoint_pnp_id(endpoint_id: &str) -> Option<String> {
        // IMMDevice::GetId retorna um identificador completo no formato
        // `\\\\?\\SWD#MMDEVAPI#{0.0.0.00000000}.{GUID}#{...}`.
        // Para localizar a chave MMDevices, precisamos somente do GUID
        // entre `}.` e o próximo `}`, descartando o sufixo de interface.
        let guid = endpoint_id
            .split("}.")
            .nth(1)?
            .split('}')
            .next()?
            .trim_start_matches('{');
        if guid.is_empty() {
            return None;
        }
        let value_name = wide("{b3f8fa53-0004-438e-9003-51a46e139bfc},2");
        // Render e Capture possuem árvores de registro separadas.
        for flow in ["Render", "Capture"] {
            let sub_key = wide(&format!(
                "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\{flow}\\{{{guid}}}\\Properties"
            ));
            let mut buffer = [0u16; 2048];
            let mut size = (buffer.len() * 2) as u32;
            let mut value_type = 0u32;
            let status = unsafe {
                RegGetValueW(
                    HKEY_LOCAL_MACHINE,
                    sub_key.as_ptr(),
                    value_name.as_ptr(),
                    RRF_RT_REG_SZ,
                    &mut value_type,
                    buffer.as_mut_ptr() as *mut c_void,
                    &mut size,
                )
            };
            if status != 0 || value_type != 1 {
                continue;
            }
            let raw = String::from_utf16_lossy(&buffer[..(size as usize / 2).min(buffer.len())]);
            let value = raw.trim_matches(char::from(0)).trim();
            let value = value.strip_prefix("{1}.").unwrap_or(value);
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
        None
    }

    fn audio_property_string(
        store: &::windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore,
        key: &::windows::Win32::Foundation::PROPERTYKEY,
    ) -> Option<String> {
        use ::windows::Win32::System::Com::CoTaskMemFree;
        use ::windows::Win32::System::Com::StructuredStorage::{
            PropVariantClear, PropVariantToStringAlloc,
        };

        let mut value = unsafe { store.GetValue(key).ok()? };
        let allocated = unsafe { PropVariantToStringAlloc(&value) };
        unsafe {
            let _ = PropVariantClear(&mut value);
        }
        let pointer = allocated.ok()?;
        if pointer.is_null() {
            return None;
        }
        let result = unsafe { pointer.to_string().ok() };
        unsafe {
            CoTaskMemFree(Some(pointer.0 as *const c_void));
        }
        result.filter(|value| !value.trim().is_empty())
    }

    fn audio_property_observed(
        store: Option<&::windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore>,
        key: &::windows::Win32::Foundation::PROPERTYKEY,
        member: &str,
        at: &str,
    ) -> Observed<String> {
        store
            .and_then(|store| audio_property_string(store, key))
            .map(|value| observed(value, "MMDevice API / IPropertyStore", member, at))
            .unwrap_or_else(|| {
                unavailable(
                    at,
                    &format!("A propriedade {member} não foi exposta pelo endpoint de áudio."),
                )
            })
    }

    fn default_audio_endpoint_ids(
        enumerator: &::windows::Win32::Media::Audio::IMMDeviceEnumerator,
        flow: ::windows::Win32::Media::Audio::EDataFlow,
    ) -> std::collections::HashSet<String> {
        use ::windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia};

        let mut ids = std::collections::HashSet::new();
        for role in [eConsole, eMultimedia, eCommunications] {
            let Ok(device) = (unsafe { enumerator.GetDefaultAudioEndpoint(flow, role) }) else {
                continue;
            };
            if let Some(id) = audio_endpoint_id(&device) {
                ids.insert(id);
            }
        }
        ids
    }

    fn collect_audio_endpoints_for_flow(
        enumerator: &::windows::Win32::Media::Audio::IMMDeviceEnumerator,
        flow: ::windows::Win32::Media::Audio::EDataFlow,
        role: AudioDeviceRole,
        role_name: &str,
        default_ids: &std::collections::HashSet<String>,
        driver_map: &std::collections::HashMap<String, PnpDriverFields>,
        problem_map: &std::collections::HashMap<String, Option<u32>>,
        at: &str,
    ) -> Result<(Vec<AudioDeviceInfo>, Vec<InventoryIssue>), String> {
        use ::windows::Win32::Devices::FunctionDiscovery::{
            PKEY_Device_DeviceDesc, PKEY_Device_FriendlyName,
        };
        use ::windows::Win32::Media::Audio::{IMMDevice, DEVICE_STATEMASK_ALL};
        use ::windows::Win32::System::Com::STGM_READ;

        let collection = unsafe {
            enumerator.EnumAudioEndpoints(
                flow,
                ::windows::Win32::Media::Audio::DEVICE_STATE(DEVICE_STATEMASK_ALL),
            )
        }
        .map_err(|error| format!("EnumAudioEndpoints({role_name}) falhou: {error}"))?;
        let count = unsafe { collection.GetCount() }
            .map_err(|error| format!("GetCount({role_name}) falhou: {error}"))?;
        let mut devices = Vec::with_capacity(count as usize);
        let mut issues = Vec::new();

        for index in 0..count {
            let device: IMMDevice = match unsafe { collection.Item(index) } {
                Ok(device) => device,
                Err(error) => {
                    issues.push(InventoryIssue {
                        code: "audio_endpoint_item_failed".into(),
                        message: format!(
                            "Não foi possível abrir o endpoint {index} da lista {role_name}: {error}"
                        ),
                        source: Some(InventorySource {
                            provider: "MMDevice API".into(),
                            member: Some("IMMDeviceCollection::Item".into()),
                            native_code: None,
                        }),
                        native_code: None,
                    });
                    continue;
                }
            };

            let endpoint_id = audio_endpoint_id(&device);
            let property_store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok();
            let name = audio_property_observed(
                property_store.as_ref(),
                &PKEY_Device_FriendlyName,
                "PKEY_Device_FriendlyName",
                at,
            );
            let name = if name.value.is_some() {
                name
            } else {
                audio_property_observed(
                    property_store.as_ref(),
                    &PKEY_Device_DeviceDesc,
                    "PKEY_Device_DeviceDesc",
                    at,
                )
            };
            // O PropertyStore do endpoint MMDevice nem sempre expõe os dados
            // do driver. Enriquecemos usando a instância PnP associada no registro
            // MMDevices e a tabela Win32_PnPSignedDriver, sem inferir pelo nome.
            let pnp_id = endpoint_id.as_deref().and_then(audio_endpoint_pnp_id);
            let driver = pnp_id
                .as_deref()
                .and_then(|id| driver_map.get(&normalize_pnp_device_id(id)));
            let manufacturer = driver
                .and_then(|fields| fields.0.clone())
                .map(|value| observed(value, "WMI/Win32_PnPSignedDriver", "DriverProviderName", at))
                .unwrap_or_else(|| unavailable(
                    at,
                    "O provedor do driver não foi encontrado para a instância PnP associada ao endpoint.",
                ));
            let driver_version = driver
                .and_then(|fields| fields.1.clone())
                .map(|value| observed(value, "WMI/Win32_PnPSignedDriver", "DriverVersion", at))
                .unwrap_or_else(|| unavailable(
                    at,
                    "A versão do driver não foi encontrada para a instância PnP associada ao endpoint.",
                ));
            let problem_code = pnp_id.as_deref().and_then(|id| {
                problem_map
                    .get(&normalize_pnp_device_id(id))
                    .copied()
                    .flatten()
            });
            let driver_status = pnp_device_state(problem_code)
                .map(|value| observed(value, "WMI/Win32_PnPEntity", "ConfigManagerErrorCode", at))
                .unwrap_or_else(|| {
                    unavailable(
                        at,
                        "O Windows não forneceu ConfigManagerErrorCode para a instância PnP associada.",
                    )
                });
            let driver_problem_code = problem_code
                .map(|value| observed(value, "WMI/Win32_PnPEntity", "ConfigManagerErrorCode", at))
                .unwrap_or_else(|| {
                    unavailable(
                        at,
                        "Código de problema PnP indisponível para a instância associada.",
                    )
                });

            let device_id = endpoint_id
                .as_ref()
                .map(|id| {
                    observed(
                        Sensitive {
                            value: id.clone(),
                            classification: SensitiveDataKind::AudioEndpointId,
                        },
                        "MMDevice API",
                        "IMMDevice::GetId",
                        at,
                    )
                })
                .unwrap_or_else(|| {
                    unavailable(at, "IMMDevice::GetId não retornou o ID do endpoint.")
                });

            let pnp_device_id = pnp_id
                .map(|id| {
                    observed(
                        Sensitive {
                            value: id,
                            classification: SensitiveDataKind::PnpInstanceId,
                        },
                        "Registro MMDevices",
                        "Properties/{b3f8fa53-0004-438e-9003-51a46e139bfc},2",
                        at,
                    )
                })
                .unwrap_or_else(|| {
                    unavailable(
                        at,
                        "O registro MMDevices não forneceu o identificador PnP associado ao endpoint.",
                    )
                });

            let is_default = endpoint_id
                .as_ref()
                .map(|id| {
                    let mut value = observed(
                        default_ids.contains(id),
                        "MMDevice API",
                        "IMMDeviceEnumerator::GetDefaultAudioEndpoint",
                        at,
                    );
                    value.note = Some(
                        "true quando este endpoint é padrão para Console, Multimídia ou Comunicações."
                            .into(),
                    );
                    value
                })
                .unwrap_or_else(|| {
                    unavailable(
                        at,
                        "Não foi possível comparar o ID do endpoint com os dispositivos padrão.",
                    )
                });

            let state = unsafe { device.GetState() }
                .map(|state| {
                    observed(
                        audio_endpoint_state_label(state.0),
                        "MMDevice API",
                        "IMMDevice::GetState",
                        at,
                    )
                })
                .unwrap_or_else(|_| {
                    unavailable(at, "IMMDevice::GetState não retornou o estado do endpoint.")
                });

            devices.push(AudioDeviceInfo {
                name,
                manufacturer,
                device_id,
                pnp_device_id,
                device_role: identified(
                    role.clone(),
                    "MMDevice API",
                    &format!("IMMDeviceEnumerator::EnumAudioEndpoints/{role_name}"),
                    at,
                ),
                is_default,
                state,
                driver_version,
                driver_status,
                driver_problem_code,
            });
        }

        Ok((devices, issues))
    }

    fn collect_audio_category_on_com_thread(
    ) -> Result<CategoryCollection<AudioPeripheralCategory>, String> {
        use ::windows::Win32::Media::Audio::{eCapture, eRender, MMDeviceEnumerator};
        use ::windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
        };

        struct ComApartment;
        impl Drop for ComApartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }

        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if initialized.0 < 0 {
            return Err(format!(
                "Não foi possível inicializar COM para consultar o áudio (HRESULT 0x{:08X}).",
                initialized.0 as u32
            ));
        }
        let _apartment = ComApartment;

        let started = Instant::now();
        let at = now_utc()
            .ok_or_else(|| "Não foi possível obter horário UTC para coletar áudio.".to_string())?;
        let enumerator: ::windows::Win32::Media::Audio::IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(
                |error| format!("Não foi possível criar o enumerador MMDevice: {error}"),
            )?;

        let render_defaults = default_audio_endpoint_ids(&enumerator, eRender);
        let capture_defaults = default_audio_endpoint_ids(&enumerator, eCapture);
        // Consulta única por coleta; os metadados são associados somente por PnP ID exato.
        let driver_map = pnp_driver_map();
        let problem_map = pnp_problem_map();

        let mut audio_devices = Vec::new();
        let mut issues = Vec::new();
        let render = collect_audio_endpoints_for_flow(
            &enumerator,
            eRender,
            AudioDeviceRole::Output,
            "eRender",
            &render_defaults,
            &driver_map,
            &problem_map,
            &at,
        );
        match render {
            Ok((mut devices, mut flow_issues)) => {
                audio_devices.append(&mut devices);
                issues.append(&mut flow_issues);
            }
            Err(error) => issues.push(InventoryIssue {
                code: "audio_output_enumeration_failed".into(),
                message: error,
                source: Some(InventorySource {
                    provider: "MMDevice API".into(),
                    member: Some("IMMDeviceEnumerator::EnumAudioEndpoints/eRender".into()),
                    native_code: None,
                }),
                native_code: None,
            }),
        }

        let capture = collect_audio_endpoints_for_flow(
            &enumerator,
            eCapture,
            AudioDeviceRole::Input,
            "eCapture",
            &capture_defaults,
            &driver_map,
            &problem_map,
            &at,
        );
        match capture {
            Ok((mut devices, mut flow_issues)) => {
                audio_devices.append(&mut devices);
                issues.append(&mut flow_issues);
            }
            Err(error) => issues.push(InventoryIssue {
                code: "audio_input_enumeration_failed".into(),
                message: error,
                source: Some(InventorySource {
                    provider: "MMDevice API".into(),
                    member: Some("IMMDeviceEnumerator::EnumAudioEndpoints/eCapture".into()),
                    native_code: None,
                }),
                native_code: None,
            }),
        }

        let finished_at = now_utc().unwrap_or_else(|| at.clone());
        let state = if !audio_devices.is_empty() {
            InventoryValueState::Available
        } else if issues.is_empty() {
            InventoryValueState::NotDetected
        } else {
            InventoryValueState::Error
        };
        let data = (state == InventoryValueState::Available).then_some(AudioPeripheralCategory {
            audio_devices,
            peripherals: Vec::new(),
        });
        Ok(CategoryCollection {
            state,
            started_at: at,
            finished_at,
            duration_ms: started.elapsed().as_millis().max(1).min(u64::MAX as u128) as u64,
            data,
            issues,
            warnings: vec![
                "Esta etapa enumera endpoints de reprodução e captura. Outros periféricos serão coletados separadamente."
                    .into(),
            ],
        })
    }

    pub(super) fn collect_audio_category(
    ) -> Result<CategoryCollection<AudioPeripheralCategory>, String> {
        std::thread::Builder::new()
            .name("qboa-audio-inventory".into())
            .spawn(collect_audio_category_on_com_thread)
            .map_err(|error| format!("Não foi possível iniciar a coleta de áudio: {error}"))?
            .join()
            .map_err(|_| {
                String::from("A thread de coleta de áudio foi encerrada inesperadamente.")
            })?
    }

    fn audio_endpoint_registry_guid(endpoint_id: &str) -> Option<String> {
        let guid = endpoint_id
            .split("}.")
            .nth(1)?
            .split('}')
            .next()?
            .trim_start_matches('{');
        let valid = guid.len() == 36
            && guid.chars().filter(|ch| *ch == '-').count() == 4
            && guid.chars().all(|ch| ch.is_ascii_hexdigit() || ch == '-');
        valid.then(|| guid.to_string())
    }

    fn audio_property_key_diagnostic(
        store: &::windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore,
        target: &::windows::Win32::Foundation::PROPERTYKEY,
    ) -> String {
        let count = match unsafe { store.GetCount() } {
            Ok(count) => count,
            Err(error) => {
                let hresult = error.code().0 as u32;
                return format!(
                    "IPropertyStore::GetCount falhou (HRESULT=0x{hresult:08X}): {error}; nenhuma chave foi enumerada."
                );
            }
        };

        let target_guid = &target.fmtid;
        let mut entries = Vec::new();
        let mut target_found = false;
        let limit = count.min(512);
        for index in 0..limit {
            let mut key = ::windows::Win32::Foundation::PROPERTYKEY::default();
            match unsafe { store.GetAt(index, &mut key) } {
                Ok(()) => {
                    let guid = format!(
                        "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
                        key.fmtid.data1,
                        key.fmtid.data2,
                        key.fmtid.data3,
                        key.fmtid.data4[0],
                        key.fmtid.data4[1],
                        key.fmtid.data4[2],
                        key.fmtid.data4[3],
                        key.fmtid.data4[4],
                        key.fmtid.data4[5],
                        key.fmtid.data4[6],
                        key.fmtid.data4[7],
                    );
                    let matches_target = key.fmtid == *target_guid && key.pid == target.pid;
                    target_found |= matches_target;
                    entries.push(format!(
                        "GetAt[{index}] HRESULT=0x00000000 GUID={{{guid}}} PID={}{}",
                        key.pid,
                        if matches_target { " [SYSFX]" } else { "" }
                    ));
                }
                Err(error) => {
                    let hresult = error.code().0 as u32;
                    entries.push(format!(
                        "GetAt[{index}] HRESULT=0x{hresult:08X}: {error}; enumeração interrompida."
                    ));
                    break;
                }
            }
        }

        let truncation = if count > limit {
            format!("; listagem limitada a {limit} de {count} propriedades")
        } else {
            String::new()
        };
        format!(
            "IPropertyStore::GetCount HRESULT=0x00000000 count={count}; chave SysFx GUID={{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}} PID={}; presente_na_enumeração={target_found}{truncation}. {}",
            target_guid.data1,
            target_guid.data2,
            target_guid.data3,
            target_guid.data4[0],
            target_guid.data4[1],
            target_guid.data4[2],
            target_guid.data4[3],
            target_guid.data4[4],
            target_guid.data4[5],
            target_guid.data4[6],
            target_guid.data4[7],
            target.pid,
            entries.join("; ")
        )
    }

    fn audio_system_effects_disabled_from_store(
        property_store: Result<
            &::windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore,
            &::windows::core::Error,
        >,
        at: &str,
    ) -> Observed<bool> {
        use ::windows::core::GUID;
        use ::windows::Win32::Foundation::PROPERTYKEY;
        use ::windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
        use ::windows::Win32::System::Com::StructuredStorage::{
            PropVariantClear, PropVariantToUInt32,
        };

        // PKEY_AudioEndpoint_Disable_SysFx = {1DA5D803-D492-4EDD-8C23-E0C0FFEE7F0E}, PID 5.
        let key = PROPERTYKEY {
            fmtid: GUID {
                data1: 0x1DA5D803,
                data2: 0xD492,
                data3: 0x4EDD,
                data4: [0x8C, 0x23, 0xE0, 0xC0, 0xFF, 0xEE, 0x7F, 0x0E],
            },
            pid: 5,
        };

        let store = match property_store {
            Ok(store) => store,
            Err(error) => {
                let hresult = error.code().0 as u32;
                return unavailable(
                    at,
                    &format!(
                        "IMMDevice::OpenPropertyStore(STGM_READ) falhou (HRESULT 0x{hresult:08X}): {error}. A enumeração GetCount/GetAt não pôde ser executada sem o PropertyStore."
                    ),
                );
            }
        };

        let enumeration = audio_property_key_diagnostic(store, &key);
        let mut value: PROPVARIANT = match unsafe { store.GetValue(&key) } {
            Ok(value) => value,
            Err(error) => {
                let hresult = error.code().0 as u32;
                return unavailable(
                    at,
                    &format!(
                        "IPropertyStore::GetValue(PKEY_AudioEndpoint_Disable_SysFx) falhou (HRESULT 0x{hresult:08X}): {error}. Enumeração: {enumeration}"
                    ),
                );
            }
        };

        let vartype = value.vt().0;
        if vartype != 19 {
            let clear_result = unsafe { PropVariantClear(&mut value) };
            let clear_diagnostic = match clear_result {
                Ok(()) => "PropVariantClear HRESULT=0x00000000".to_string(),
                Err(error) => format!(
                    "PropVariantClear HRESULT=0x{:08X}: {error}",
                    error.code().0 as u32
                ),
            };
            return unavailable(
                at,
                &format!(
                    "IPropertyStore::GetValue retornou VT=0x{vartype:04X}; esperado VT_UI4 (0x0013). HRESULT=0x00000000; {clear_diagnostic}. Enumeração: {enumeration}"
                ),
            );
        }

        let raw = unsafe { PropVariantToUInt32(&value) };
        let clear_result = unsafe { PropVariantClear(&mut value) };
        let raw = match raw {
            Ok(raw) => raw,
            Err(error) => {
                let hresult = error.code().0 as u32;
                return unavailable(
                    at,
                    &format!(
                        "PropVariantToUInt32 falhou após validar VT_UI4 (HRESULT 0x{hresult:08X}): {error}. Enumeração: {enumeration}"
                    ),
                );
            }
        };
        if let Err(error) = clear_result {
            let hresult = error.code().0 as u32;
            return unavailable(
                at,
                &format!(
                    "PropVariantClear falhou após leitura VT_UI4={raw} (HRESULT 0x{hresult:08X}): {error}. Enumeração: {enumeration}"
                ),
            );
        }

        match raw {
            0 => observed(
                false,
                "MMDevice API / IPropertyStore",
                &format!(
                    "PKEY_AudioEndpoint_Disable_SysFx (VT_UI4=0; efeitos habilitados). Enumeração: {enumeration}"
                ),
                at,
            ),
            1 => observed(
                true,
                "MMDevice API / IPropertyStore",
                &format!(
                    "PKEY_AudioEndpoint_Disable_SysFx (VT_UI4=1; efeitos desabilitados). Enumeração: {enumeration}"
                ),
                at,
            ),
            other => unavailable(
                at,
                &format!(
                    "PKEY_AudioEndpoint_Disable_SysFx retornou VT_UI4={other}; esperado 0 ou 1. HRESULT=0x00000000. Enumeração: {enumeration}"
                ),
            ),
        }
    }

    fn audio_sysfx_registry_diagnostic(
        endpoint_id: Option<&str>,
        flow_name: &str,
        store_name: &str,
    ) -> String {
        let Some(endpoint_id) = endpoint_id else {
            return format!(
                "Registro {store_name}: ID do endpoint indisponível; consulta não executada."
            );
        };
        let Some(guid) = audio_endpoint_registry_guid(endpoint_id) else {
            return format!("Registro {store_name}: não foi possível extrair o GUID do endpoint.");
        };

        const KEY_QUERY_VALUE: u32 = 0x0001;
        const ERROR_SUCCESS: i32 = 0;
        const ERROR_NO_MORE_ITEMS: i32 = 259;
        const ERROR_MORE_DATA: i32 = 234;
        const ERROR_FILE_NOT_FOUND: i32 = 2;

        let registry_path = format!(
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\{flow_name}\\{{{guid}}}\\{store_name}"
        );
        let path = format!("HKLM\\{registry_path}");
        let sub_key = wide(&registry_path);
        let mut key = 0isize;
        let open_status = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                sub_key.as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut key,
            )
        };
        if open_status != ERROR_SUCCESS {
            return format!(
                "Registro {store_name}: RegOpenKeyExW status=0x{:08X}; chave={path}; consulta de valor e enumeração não executadas.",
                open_status as u32
            );
        }

        let value_name_text = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";
        let value_name = wide(value_name_text);
        let mut value_type = 0u32;
        let mut required_size = 0u32;
        let query_size_status = unsafe {
            RegQueryValueExW(
                key,
                value_name.as_ptr(),
                ptr::null_mut(),
                &mut value_type,
                ptr::null_mut(),
                &mut required_size,
            )
        };

        let value_diagnostic = if query_size_status == ERROR_SUCCESS {
            let mut data = vec![0u8; required_size as usize];
            let mut actual_size = required_size;
            let mut actual_type = value_type;
            let query_data_status = unsafe {
                RegQueryValueExW(
                    key,
                    value_name.as_ptr(),
                    ptr::null_mut(),
                    &mut actual_type,
                    if data.is_empty() {
                        ptr::null_mut()
                    } else {
                        data.as_mut_ptr()
                    },
                    &mut actual_size,
                )
            };
            if query_data_status == ERROR_SUCCESS {
                data.truncate((actual_size as usize).min(data.len()));
                let raw = data
                    .iter()
                    .map(|byte| format!("{byte:02X}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                if actual_type == 4 && actual_size == 4 && data.len() == 4 {
                    let value = u32::from_le_bytes(data[..4].try_into().unwrap_or_default());
                    format!(
                        "RegQueryValueExW status=0x00000000; REG_DWORD=0x{value:08X} ({value}); interpretação={}; bytes_lidos={actual_size}; dados={raw}",
                        match value { 0 => "efeitos habilitados", 1 => "efeitos desabilitados", _ => "valor fora do domínio documentado (0/1)" }
                    )
                } else {
                    format!(
                        "RegQueryValueExW status=0x00000000; tipo=0x{actual_type:08X}; bytes_lidos={actual_size}; dados={raw}; não é REG_DWORD de 4 bytes"
                    )
                }
            } else {
                format!(
                    "RegQueryValueExW (dados) status=0x{:08X}; tipo_inicial=0x{value_type:08X}; tamanho_informado={required_size}; bytes_lidos=0",
                    query_data_status as u32
                )
            }
        } else {
            let meaning = if query_size_status == ERROR_FILE_NOT_FOUND {
                "chave aberta com sucesso; valor solicitado não existe"
            } else {
                "não foi possível consultar o valor"
            };
            format!(
                "RegQueryValueExW (tamanho) status=0x{:08X}; {meaning}; tipo=0x{value_type:08X}; tamanho=0",
                query_size_status as u32
            )
        };

        let mut names = Vec::new();
        let mut enum_status = ERROR_SUCCESS;
        let mut enum_limit_reached = true;
        for index in 0..512u32 {
            let mut name_buffer = [0u16; 512];
            let mut name_length = name_buffer.len() as u32;
            let mut enumerated_type = 0u32;
            let mut data_size = 0u32;
            enum_status = unsafe {
                RegEnumValueW(
                    key,
                    index,
                    name_buffer.as_mut_ptr(),
                    &mut name_length,
                    ptr::null_mut(),
                    &mut enumerated_type,
                    ptr::null_mut(),
                    &mut data_size,
                )
            };
            if enum_status == ERROR_NO_MORE_ITEMS {
                enum_limit_reached = false;
                break;
            }
            if enum_status == ERROR_MORE_DATA {
                names.push(format!("<nome_maior_que_buffer_no_indice_{index}>"));
                continue;
            }
            if enum_status != ERROR_SUCCESS {
                break;
            }
            let name = String::from_utf16_lossy(
                &name_buffer[..(name_length as usize).min(name_buffer.len())],
            );
            names.push(format!(
                "{name} (tipo=0x{enumerated_type:08X}, tamanho={data_size})"
            ));
        }

        let target_present = names.iter().any(|entry| {
            entry
                .split(" (tipo=")
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case(value_name_text))
        });
        let enumeration = if names.is_empty() {
            "nenhum nome enumerado".to_string()
        } else {
            names.join(" | ")
        };
        let enum_summary = if enum_limit_reached && enum_status == ERROR_SUCCESS {
            format!(
                "RegEnumValueW atingiu o limite de 512 nomes; valores_enumerados={}",
                names.len()
            )
        } else if enum_status == ERROR_NO_MORE_ITEMS {
            format!(
                "RegEnumValueW terminou com ERROR_NO_MORE_ITEMS; valores_enumerados={}",
                names.len()
            )
        } else {
            format!(
                "RegEnumValueW interrompido com status=0x{:08X}; valores_enumerados={}",
                enum_status as u32,
                names.len()
            )
        };
        let close_status = unsafe { RegCloseKey(key) };

        format!(
            "Registro {store_name}: RegOpenKeyExW status=0x00000000; chave={path}; {value_diagnostic}; enumeração: {enum_summary}; alvo_encontrado_na_enumeração={target_present}; nomes=[{enumeration}]; RegCloseKey status=0x{:08X}.",
            close_status as u32
        )
    }

    fn audio_system_effects_apo_instance_diagnostic() -> String {
        use ::windows::core::{IUnknown, Interface, GUID};
        use ::windows::Win32::Foundation::PROPERTYKEY;
        use ::windows::Win32::System::Com::StructuredStorage::{
            PropVariantClear, PropVariantToUInt32,
        };
        use ::windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
        use ::windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

        // A Microsoft document describes a second diagnostic route: instantiate
        // the Windows APO and query its IPropertyStore directly. This probe does
        // not call Initialize, LockForProcess, or any setter; it only activates
        // the COM class, queries IPropertyStore, and reads the master SysFx key.
        let key = PROPERTYKEY {
            fmtid: GUID {
                data1: 0x1DA5D803,
                data2: 0xD492,
                data3: 0x4EDD,
                data4: [0x8C, 0x23, 0xE0, 0xC0, 0xFF, 0xEE, 0x7F, 0x0E],
            },
            pid: 5,
        };
        let targets = [
            (
                "WM LFX APO",
                GUID {
                    data1: 0xC9453E73,
                    data2: 0x8C5C,
                    data3: 0x4463,
                    data4: [0x99, 0x84, 0xAF, 0x8B, 0xAB, 0x2F, 0x54, 0x47],
                },
            ),
            (
                "WM GFX APO",
                GUID {
                    data1: 0x13AB3EBD,
                    data2: 0x137E,
                    data3: 0x4903,
                    data4: [0x9D, 0x89, 0x60, 0xBE, 0x82, 0x77, 0xFD, 0x17],
                },
            ),
        ];

        let mut diagnostics = Vec::new();
        for (name, clsid) in targets {
            let activation: ::windows::core::Result<IUnknown> =
                unsafe { CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER) };
            let object = match activation {
                Ok(object) => {
                    diagnostics.push(format!("{name}: CoCreateInstance HRESULT=0x00000000"));
                    object
                }
                Err(error) => {
                    diagnostics.push(format!(
                        "{name}: CoCreateInstance HRESULT=0x{:08X}: {error}",
                        error.code().0 as u32
                    ));
                    continue;
                }
            };

            let store: IPropertyStore = match object.cast() {
                Ok(store) => {
                    diagnostics.push(format!(
                        "{name}: QueryInterface(IPropertyStore) HRESULT=0x00000000"
                    ));
                    store
                }
                Err(error) => {
                    diagnostics.push(format!(
                        "{name}: QueryInterface(IPropertyStore) HRESULT=0x{:08X}: {error}",
                        error.code().0 as u32
                    ));
                    continue;
                }
            };

            let enumeration = audio_property_key_diagnostic(&store, &key);
            let mut value = match unsafe { store.GetValue(&key) } {
                Ok(value) => value,
                Err(error) => {
                    diagnostics.push(format!(
                        "{name}: IPropertyStore::GetValue(PKEY_AudioEndpoint_Disable_SysFx) HRESULT=0x{:08X}: {error}; enumeração: {enumeration}",
                        error.code().0 as u32
                    ));
                    continue;
                }
            };

            let vartype = value.vt().0;
            if vartype != 19 {
                let clear = match unsafe { PropVariantClear(&mut value) } {
                    Ok(()) => "PropVariantClear HRESULT=0x00000000".to_string(),
                    Err(error) => format!(
                        "PropVariantClear HRESULT=0x{:08X}: {error}",
                        error.code().0 as u32
                    ),
                };
                diagnostics.push(format!(
                    "{name}: GetValue HRESULT=0x00000000; VT=0x{vartype:04X}, esperado VT_UI4 (0x0013); {clear}; enumeração: {enumeration}"
                ));
                continue;
            }

            let raw = unsafe { PropVariantToUInt32(&value) };
            let clear = unsafe { PropVariantClear(&mut value) };
            match (raw, clear) {
                (Ok(raw), Ok(())) => {
                    let meaning = match raw {
                        0 => "efeitos habilitados",
                        1 => "efeitos desabilitados",
                        _ => "valor fora do domínio documentado (0/1)",
                    };
                    diagnostics.push(format!(
                        "{name}: GetValue HRESULT=0x00000000; VT_UI4={raw} ({meaning}); PropVariantClear HRESULT=0x00000000; enumeração: {enumeration}"
                    ));
                }
                (Err(error), clear_result) => {
                    let clear_detail = match clear_result {
                        Ok(()) => "PropVariantClear HRESULT=0x00000000".to_string(),
                        Err(clear_error) => format!(
                            "PropVariantClear HRESULT=0x{:08X}: {clear_error}",
                            clear_error.code().0 as u32
                        ),
                    };
                    diagnostics.push(format!(
                        "{name}: PropVariantToUInt32 HRESULT=0x{:08X}: {error}; {clear_detail}; enumeração: {enumeration}",
                        error.code().0 as u32
                    ));
                }
                (Ok(raw), Err(error)) => diagnostics.push(format!(
                    "{name}: VT_UI4={raw}; PropVariantClear HRESULT=0x{:08X}: {error}; enumeração: {enumeration}",
                    error.code().0 as u32
                )),
            }
        }

        format!(
            "Consulta read-only direta às instâncias COM dos APOs Windows (sem Initialize/LockForProcess): {}",
            diagnostics.join(" | ")
        )
    }

    fn audio_system_effects_disabled_observed(
        device: &::windows::Win32::Media::Audio::IMMDevice,
        endpoint_id: Option<&str>,
        flow_name: &str,
        legacy_property_store: Result<
            &::windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore,
            &::windows::core::Error,
        >,
        at: &str,
    ) -> Observed<bool> {
        use ::windows::core::GUID;
        use ::windows::Win32::Media::Audio::IAudioSystemEffectsPropertyStore;
        use ::windows::Win32::System::Com::StructuredStorage::{
            InitPropVariantFromCLSID, PropVariantClear,
        };
        use ::windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, STGM_READ};
        use ::windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

        // Cada GUID identifica um contexto de APO. Default, User e Volatile
        // são subrepositórios independentes dentro de cada contexto.
        // Os GUIDs adicionais vieram das chaves FxPropertyStore do endpoint.
        let contexts = [
            (
                "WMALFXGFXAPO_Context",
                GUID {
                    data1: 0xB13412EE,
                    data2: 0x07AF,
                    data3: 0x4C57,
                    data4: [0xB0, 0x8B, 0xE3, 0x27, 0xF8, 0xDB, 0x08, 0x5B],
                },
            ),
            (
                "FxPropertyStore {08E54AB7-FF00-4B50-92BB-63D6DC1EF8EA}",
                GUID {
                    data1: 0x08E54AB7,
                    data2: 0xFF00,
                    data3: 0x4B50,
                    data4: [0x92, 0xBB, 0x63, 0xD6, 0xDC, 0x1E, 0xF8, 0xEA],
                },
            ),
            (
                "FxPropertyStore {45DA5C30-2837-4AC4-B1E2-50ACC3865974}",
                GUID {
                    data1: 0x45DA5C30,
                    data2: 0x2837,
                    data3: 0x4AC4,
                    data4: [0xB1, 0xE2, 0x50, 0xAC, 0xC3, 0x86, 0x59, 0x74],
                },
            ),
        ];

        let mut diagnostics = Vec::new();
        for (context_name, context) in contexts {
            let activation = unsafe { InitPropVariantFromCLSID(&context) };
            let mut activation_param = match activation {
                Ok(value) => value,
                Err(error) => {
                    diagnostics.push(format!(
                        "{context_name}: InitPropVariantFromCLSID falhou (HRESULT=0x{:08X}): {error}",
                        error.code().0 as u32
                    ));
                    continue;
                }
            };

            let activated = unsafe {
                device.Activate::<IAudioSystemEffectsPropertyStore>(
                    CLSCTX_INPROC_SERVER,
                    Some(&activation_param),
                )
            };
            let clear_result = unsafe { PropVariantClear(&mut activation_param) };
            let clear_diagnostic = match clear_result {
                Ok(()) => "PropVariantClear HRESULT=0x00000000".to_string(),
                Err(error) => format!(
                    "PropVariantClear HRESULT=0x{:08X}: {error}",
                    error.code().0 as u32
                ),
            };

            let effects_store = match activated {
                Ok(store) => store,
                Err(error) => {
                    diagnostics.push(format!(
                        "{context_name}: IMMDevice::Activate falhou (HRESULT=0x{:08X}): {error}; {clear_diagnostic}",
                        error.code().0 as u32
                    ));
                    continue;
                }
            };
            diagnostics.push(format!(
                "{context_name}: Activate HRESULT=0x00000000; {clear_diagnostic}"
            ));

            let mut inspect = |result: ::windows::core::Result<IPropertyStore>,
                               substore_name: &str|
             -> Option<Observed<bool>> {
                match result {
                    Ok(store) => {
                        let mut value = audio_system_effects_disabled_from_store(Ok(&store), at);
                        let detail = value.note.clone().unwrap_or_else(|| {
                            "GetValue concluído sem diagnóstico adicional.".into()
                        });
                        diagnostics.push(format!(
                            "{context_name}/{substore_name}: abertura HRESULT=0x00000000; {detail}"
                        ));
                        if value.state == InventoryValueState::Available {
                            value.note = Some(format!(
                                "SysFx encontrado em {context_name}/{substore_name}. {}",
                                diagnostics.join(" | ")
                            ));
                            Some(value)
                        } else {
                            None
                        }
                    }
                    Err(error) => {
                        diagnostics.push(format!(
                            "{context_name}/{substore_name}: abertura falhou (HRESULT=0x{:08X}): {error}",
                            error.code().0 as u32
                        ));
                        None
                    }
                }
            };

            if let Some(value) = inspect(
                unsafe { effects_store.OpenDefaultPropertyStore(STGM_READ.0) },
                "DefaultPropertyStore",
            ) {
                return value;
            }
            if let Some(value) = inspect(
                unsafe { effects_store.OpenUserPropertyStore(STGM_READ.0) },
                "UserPropertyStore",
            ) {
                return value;
            }
            if let Some(value) = inspect(
                unsafe { effects_store.OpenVolatilePropertyStore(STGM_READ.0) },
                "VolatilePropertyStore",
            ) {
                return value;
            }
        }

        let mut fallback = audio_system_effects_disabled_from_store(legacy_property_store, at);
        let legacy_diagnostic = fallback
            .note
            .clone()
            .unwrap_or_else(|| "rota legada sem diagnóstico adicional".into());
        let properties_diagnostic =
            audio_sysfx_registry_diagnostic(endpoint_id, flow_name, "Properties");
        let fx_properties_diagnostic =
            audio_sysfx_registry_diagnostic(endpoint_id, flow_name, "FxProperties");
        let registry_diagnostic = format!("{properties_diagnostic} {fx_properties_diagnostic}");
        let apo_instance_diagnostic = audio_system_effects_apo_instance_diagnostic();
        fallback.note = Some(format!(
            "Nenhum dos três contextos FxPropertyStore testados expôs PKEY_AudioEndpoint_Disable_SysFx como VT_UI4=0/1. Diagnóstico das rotas APO: {}. Rota oficial IMMDevice::OpenPropertyStore: {legacy_diagnostic}. Comparação read-only do Registro Properties/FxProperties: {registry_diagnostic}. {apo_instance_diagnostic}",
            diagnostics.join(" | ")
        ));
        fallback
    }

    fn audio_apo_property_label(pid: u32) -> Option<(&'static str, &'static str)> {
        match pid {
            1 => Some(("pre_mix", "PKEY_FX_PreMixEffectClsid")),
            2 => Some(("post_mix", "PKEY_FX_PostMixEffectClsid")),
            5 => Some(("stream", "PKEY_FX_StreamEffectClsid")),
            6 => Some(("mode", "PKEY_FX_ModeEffectClsid")),
            7 => Some(("endpoint", "PKEY_FX_EndpointEffectClsid")),
            _ => None,
        }
    }

    fn audio_apo_clsid_values(endpoint_id: &str, flow: &str, pid: u32) -> Vec<String> {
        // Os CLSIDs dos APOs não ficam no IPropertyStore aberto por IMMDevice.
        // O driver os declara em MMDevices\\Audio\\{Render|Capture}\\{GUID}\\FxProperties.
        let Some(guid) = audio_endpoint_registry_guid(endpoint_id) else {
            return Vec::new();
        };
        let path = format!(
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\{flow}\\{{{guid}}}\\FxProperties"
        );
        let value_name = format!("{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},{pid}");
        read_registry_string(&path, &value_name)
            .map(|raw| {
                raw.split(';')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(|value| value.trim_matches(['{', '}']).to_ascii_uppercase())
                    .filter(|value| {
                        value.len() == 36
                            && value.chars().filter(|ch| *ch == '-').count() == 4
                            && value.chars().all(|ch| ch.is_ascii_hexdigit() || ch == '-')
                    })
                    .map(|value| format!("{{{value}}}"))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn audio_apo_friendly_name(clsid: &str, at: &str) -> Observed<String> {
        let path = format!("SOFTWARE\\Classes\\CLSID\\{clsid}");
        read_registry_string(&path, "")
            .map(|name| observed(name, "Windows COM Registry", "CLSID default value", at))
            .unwrap_or_else(|| {
                unavailable(
                    at,
                    "O CLSID foi identificado, mas não há nome amigável registrado.",
                )
            })
    }

    fn collect_audio_enhancements_on_com_thread(
    ) -> Result<CategoryCollection<AudioEnhancementsCategory>, String> {
        use ::windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
        use ::windows::Win32::Media::Audio::{
            eCapture, eRender, IMMDevice, MMDeviceEnumerator, DEVICE_STATEMASK_ALL,
        };
        use ::windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
            STGM_READ,
        };

        struct ComApartment;
        impl Drop for ComApartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }

        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if initialized.0 < 0 {
            return Err(format!(
                "Não foi possível inicializar COM para consultar aprimoramentos de áudio (HRESULT 0x{:08X}).",
                initialized.0 as u32
            ));
        }
        let _apartment = ComApartment;
        let started = Instant::now();
        let at = now_utc().ok_or_else(|| {
            "Não foi possível obter horário UTC para consultar aprimoramentos de áudio.".to_string()
        })?;
        let enumerator: ::windows::Win32::Media::Audio::IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(
                |error| format!("Não foi possível criar o enumerador MMDevice: {error}"),
            )?;

        let mut endpoints = Vec::new();
        let mut issues = Vec::new();
        for (flow, flow_name, role) in [
            (eRender, "Render", AudioDeviceRole::Output),
            (eCapture, "Capture", AudioDeviceRole::Input),
        ] {
            let collection = match unsafe {
                enumerator.EnumAudioEndpoints(
                    flow,
                    ::windows::Win32::Media::Audio::DEVICE_STATE(DEVICE_STATEMASK_ALL),
                )
            } {
                Ok(collection) => collection,
                Err(error) => {
                    issues.push(InventoryIssue {
                        code: format!(
                            "audio_enhancements_{}_failed",
                            flow_name.to_ascii_lowercase()
                        ),
                        message: format!(
                            "Não foi possível enumerar endpoints {flow_name}: {error}"
                        ),
                        source: Some(InventorySource {
                            provider: "MMDevice API".into(),
                            member: Some("IMMDeviceEnumerator::EnumAudioEndpoints".into()),
                            native_code: None,
                        }),
                        native_code: None,
                    });
                    continue;
                }
            };
            let count = unsafe { collection.GetCount() }
                .map_err(|error| format!("GetCount({flow_name}) falhou: {error}"))?;
            for index in 0..count {
                let device: IMMDevice = match unsafe { collection.Item(index) } {
                    Ok(device) => device,
                    Err(error) => {
                        issues.push(InventoryIssue {
                            code: "audio_enhancements_endpoint_failed".into(),
                            message: format!(
                                "Não foi possível abrir o endpoint {index} de {flow_name}: {error}"
                            ),
                            source: Some(InventorySource {
                                provider: "MMDevice API".into(),
                                member: Some("IMMDeviceCollection::Item".into()),
                                native_code: None,
                            }),
                            native_code: None,
                        });
                        continue;
                    }
                };
                let endpoint_id = audio_endpoint_id(&device);
                let property_store_result = unsafe { device.OpenPropertyStore(STGM_READ) };
                let property_store = property_store_result.as_ref().ok();
                let name = audio_property_observed(
                    property_store,
                    &PKEY_Device_FriendlyName,
                    "PKEY_Device_FriendlyName",
                    &at,
                );
                let device_id = endpoint_id
                    .as_ref()
                    .map(|value| {
                        observed(
                            Sensitive {
                                value: value.clone(),
                                classification: SensitiveDataKind::AudioEndpointId,
                            },
                            "MMDevice API",
                            "IMMDevice::GetId",
                            &at,
                        )
                    })
                    .unwrap_or_else(|| {
                        unavailable(&at, "IMMDevice::GetId não retornou o ID do endpoint.")
                    });
                let state = unsafe { device.GetState() }
                    .map(|value| {
                        observed(
                            audio_endpoint_state_label(value.0),
                            "MMDevice API",
                            "IMMDevice::GetState",
                            &at,
                        )
                    })
                    .unwrap_or_else(|_| {
                        unavailable(
                            &at,
                            "IMMDevice::GetState não retornou o estado do endpoint.",
                        )
                    });
                let system_effects_disabled = audio_system_effects_disabled_observed(
                    &device,
                    endpoint_id.as_deref(),
                    flow_name,
                    property_store_result.as_ref().map_err(|error| error),
                    &at,
                );
                let mut effects = Vec::new();
                if let Some(endpoint_id) = endpoint_id.as_deref() {
                    for pid in [1, 2, 5, 6, 7] {
                        let Some((category, property)) = audio_apo_property_label(pid) else {
                            continue;
                        };
                        for clsid in audio_apo_clsid_values(endpoint_id, flow_name, pid) {
                            effects.push(AudioEndpointApoInfo {
                                category: category.into(),
                                name: audio_apo_friendly_name(&clsid, &at),
                                clsid,
                                property: property.into(),
                            });
                        }
                    }
                }
                endpoints.push(AudioEnhancementEndpointInfo {
                    name,
                    device_id,
                    device_role: identified(
                        role.clone(),
                        "MMDevice API",
                        &format!("IMMDeviceEnumerator::EnumAudioEndpoints/{flow_name}"),
                        &at,
                    ),
                    state,
                    system_effects_disabled,
                    effects,
                });
            }
        }

        let finished_at = now_utc().unwrap_or_else(|| at.clone());
        let state = if !endpoints.is_empty() {
            InventoryValueState::Available
        } else if issues.is_empty() {
            InventoryValueState::NotDetected
        } else {
            InventoryValueState::Error
        };
        let data = (state == InventoryValueState::Available)
            .then_some(AudioEnhancementsCategory { endpoints });
        Ok(CategoryCollection {
            state,
            started_at: at,
            finished_at,
            duration_ms: started.elapsed().as_millis().max(1).min(u64::MAX as u128) as u64,
            data,
            issues,
            warnings: vec![
                "Esta coleta lê os CLSIDs APO declarados em FxProperties no Registro MMDevices e consulta o sinalizador global de efeitos. A presença de um APO associado não garante que esteja ativo no fluxo atual; nenhuma configuração é alterada.".into(),
            ],
        })
    }

    pub(super) fn collect_audio_enhancements_category(
    ) -> Result<CategoryCollection<AudioEnhancementsCategory>, String> {
        std::thread::Builder::new()
            .name("qboa-audio-enhancements".into())
            .spawn(collect_audio_enhancements_on_com_thread)
            .map_err(|error| {
                format!("Não foi possível iniciar a coleta de aprimoramentos: {error}")
            })?
            .join()
            .map_err(|_| {
                String::from("A thread de aprimoramentos de áudio foi encerrada inesperadamente.")
            })?
    }

    fn now_utc() -> Option<String> {
        let mut file_time = FileTime { low: 0, high: 0 };
        let mut system_time = SystemTime {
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
            GetSystemTimeAsFileTime(&mut file_time);
            if FileTimeToSystemTime(&file_time, &mut system_time) == 0 {
                return None;
            }
        }
        Some(format_system_time(&system_time))
    }

    fn format_system_time(value: &SystemTime) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            value.year, value.month, value.day, value.hour, value.minute, value.second
        )
    }

    fn file_time_to_iso(value: FileTime) -> Option<String> {
        let mut system_time = SystemTime {
            year: 0,
            month: 0,
            day_of_week: 0,
            day: 0,
            hour: 0,
            minute: 0,
            second: 0,
            milliseconds: 0,
        };
        let ok = unsafe { FileTimeToSystemTime(&value, &mut system_time) };
        (ok != 0).then(|| format_system_time(&system_time))
    }

    fn read_registry_string(path: &str, name: &str) -> Option<String> {
        let path = wide(path);
        let name = wide(name);
        let mut buffer = vec![0u16; 4096];
        let mut bytes = (buffer.len() * std::mem::size_of::<u16>()) as u32;
        let mut kind = 0u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                path.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                &mut kind,
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if result != 0 {
            return None;
        }
        let length = (bytes as usize / 2).min(buffer.len());
        let end = buffer[..length]
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(length);
        let value = String::from_utf16_lossy(&buffer[..end]).trim().to_string();
        (!value.is_empty() && !is_placeholder(&value)).then_some(value)
    }

    fn read_registry_dword(path: &str, name: &str) -> Option<u32> {
        let path = wide(path);
        let name = wide(name);
        let mut value = 0u32;
        let mut bytes = std::mem::size_of::<u32>() as u32;
        let mut kind = 0u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                path.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                &mut kind,
                (&mut value as *mut u32).cast(),
                &mut bytes,
            )
        };
        (result == 0 && bytes == 4).then_some(value)
    }

    fn is_placeholder(value: &str) -> bool {
        let normalized = value.trim().to_ascii_lowercase();
        normalized.is_empty()
            || normalized.contains("to be filled")
            || normalized == "default string"
            || normalized == "system product name"
            || normalized == "unknown"
    }

    fn observed<T>(value: T, provider: &str, member: &str, at: &str) -> Observed<T> {
        Observed {
            value: Some(value),
            state: InventoryValueState::Available,
            confidence: InventoryConfidence::Confirmed,
            source: Some(InventorySource {
                provider: provider.into(),
                member: Some(member.into()),
                native_code: None,
            }),
            collected_at: at.into(),
            note: None,
        }
    }

    fn identified<T>(value: T, provider: &str, member: &str, at: &str) -> Observed<T> {
        Observed {
            value: Some(value),
            state: InventoryValueState::Available,
            confidence: InventoryConfidence::Identified,
            source: Some(InventorySource {
                provider: provider.into(),
                member: Some(member.into()),
                native_code: None,
            }),
            collected_at: at.into(),
            note: None,
        }
    }

    fn unavailable<T>(at: &str, note: &str) -> Observed<T> {
        Observed {
            value: None,
            state: InventoryValueState::Unavailable,
            confidence: InventoryConfidence::Unavailable,
            source: None,
            collected_at: at.into(),
            note: Some(note.into()),
        }
    }

    fn registry_string(name: &str, at: &str) -> Observed<String> {
        read_registry_string(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", name)
            .map(|value| observed(value, "Windows Registry", name, at))
            .unwrap_or_else(|| unavailable(at, "Valor não informado pelo Registro do Windows."))
    }

    fn normalize_windows_product_name(
        registry_name: Observed<String>,
        edition: &Observed<String>,
        build: &Observed<u32>,
        at: &str,
    ) -> Observed<String> {
        if edition.value.as_deref() == Some("IoTEnterpriseS") && build.value == Some(26100) {
            observed(
                "Windows 11 IoT Enterprise LTSC 2024".to_string(),
                "Windows identity normalization",
                "EditionID=IoTEnterpriseS + CurrentBuildNumber=26100",
                at,
            )
        } else {
            registry_name
        }
    }

    fn registry_dword(name: &str, at: &str) -> Observed<u32> {
        read_registry_dword(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", name)
            .map(|value| observed(value, "Windows Registry", name, at))
            .unwrap_or_else(|| unavailable(at, "Valor não informado pelo Registro do Windows."))
    }

    fn os_version(at: &str) -> Observed<String> {
        let mut version = OsVersionInfo {
            size: std::mem::size_of::<OsVersionInfo>() as u32,
            major: 0,
            minor: 0,
            build: 0,
            platform_id: 0,
            service_pack: [0; 128],
            service_pack_major: 0,
            service_pack_minor: 0,
            suite_mask: 0,
            product_type: 0,
            reserved: 0,
        };
        if unsafe { RtlGetVersion(&mut version) } != 0 {
            return unavailable(
                at,
                "RtlGetVersion não conseguiu identificar a versão do Windows.",
            );
        }
        observed(
            format!("{}.{}.{}", version.major, version.minor, version.build),
            "ntdll!RtlGetVersion",
            "major.minor.build",
            at,
        )
    }

    fn domain_or_workgroup(at: &str) -> Observed<String> {
        let mut name = ptr::null_mut();
        let mut status = 0u32;
        let result = unsafe { NetGetJoinInformation(ptr::null(), &mut name, &mut status) };
        if result != 0 || name.is_null() {
            return unavailable(
                at,
                "NetGetJoinInformation não retornou domínio ou grupo de trabalho.",
            );
        }

        let mut length = 0usize;
        unsafe {
            while *name.add(length) != 0 {
                length += 1;
            }
        }
        let value = unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(name, length)) };
        unsafe {
            NetApiBufferFree(name.cast());
        }

        if value.trim().is_empty() {
            return unavailable(at, "O Windows retornou um nome de associação vazio.");
        }
        let member = match status {
            2 => "workgroup",
            3 => "domain",
            _ => "join_name",
        };
        observed(value, "Netapi32!NetGetJoinInformation", member, at)
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct SmbiosStructure {
        structure_type: u8,
        offset: usize,
        formatted_length: usize,
        strings_start: usize,
        strings_end: usize,
    }

    /// Percorre a tabela incrementalmente e interrompe assim que encontra a
    /// estrutura solicitada. Estruturas posteriores não invalidam um resultado
    /// que já foi validado; dados malformados antes do alvo continuam sendo rejeitados.
    fn smbios_find_structure(
        table: &[u8],
        mut matches: impl FnMut(&[u8], SmbiosStructure) -> bool,
    ) -> Option<SmbiosStructure> {
        let mut offset = 0usize;

        while offset < table.len() {
            if table.len().checked_sub(offset)? < 4 {
                return None;
            }

            let structure_type = table[offset];
            let formatted_length = table[offset + 1] as usize;
            if formatted_length < 4 {
                return None;
            }
            let formatted_end = offset.checked_add(formatted_length)?;
            if formatted_end > table.len() {
                return None;
            }

            let strings_start = formatted_end;
            let strings_end = table[strings_start..]
                .windows(2)
                .position(|pair| pair == [0, 0])
                .map(|position| strings_start + position)?;

            let structure = SmbiosStructure {
                structure_type,
                offset,
                formatted_length,
                strings_start,
                strings_end,
            };
            if matches(table, structure) {
                return Some(structure);
            }

            offset = strings_end.checked_add(2)?;
            if structure_type == 127 {
                return None;
            }
        }

        None
    }

    fn smbios_structure_strings(table: &[u8], structure: SmbiosStructure) -> Vec<&[u8]> {
        if structure.strings_start == structure.strings_end {
            Vec::new()
        } else {
            table[structure.strings_start..structure.strings_end]
                .split(|byte| *byte == 0)
                .collect()
        }
    }

    fn smbios_strings_from_structure(
        table: &[u8],
        structure: SmbiosStructure,
        indexes: &[usize],
    ) -> Option<Vec<String>> {
        let strings = smbios_structure_strings(table, structure);
        indexes
            .iter()
            .map(|index| {
                if *index >= structure.formatted_length {
                    return None;
                }
                let string_index = table[structure.offset + *index] as usize;
                if string_index == 0 {
                    return Some(String::new());
                }
                strings
                    .get(string_index - 1)
                    .map(|bytes| String::from_utf8_lossy(bytes).trim().to_string())
            })
            .collect()
    }

    fn smbios_strings(table: &[u8], wanted_type: u8, indexes: &[usize]) -> Option<Vec<String>> {
        let structure = smbios_find_structure(table, |_, structure| {
            structure.structure_type == wanted_type
        })?;
        smbios_strings_from_structure(table, structure, indexes)
    }

    /// Type 2 pode aparecer mais de uma vez. Seleciona explicitamente a estrutura
    /// cujo Board Type (offset 0x0D) identifica uma placa-mãe (0x0A).
    fn smbios_motherboard_strings(table: &[u8], indexes: &[usize]) -> Option<Vec<String>> {
        const BASEBOARD_TYPE_OFFSET: usize = 0x0D;
        const MOTHERBOARD: u8 = 0x0A;

        let structure = smbios_find_structure(table, |table, structure| {
            structure.structure_type == 2
                && structure.formatted_length > BASEBOARD_TYPE_OFFSET
                && table[structure.offset + BASEBOARD_TYPE_OFFSET] == MOTHERBOARD
        })?;
        smbios_strings_from_structure(table, structure, indexes)
    }

    fn smbios_byte_field(table: &[u8], wanted_type: u8, field_offset: usize) -> Option<u8> {
        let structure = smbios_find_structure(table, |_, structure| {
            structure.structure_type == wanted_type
        })?;
        (field_offset < structure.formatted_length).then(|| table[structure.offset + field_offset])
    }

    fn smbios_table() -> Option<Vec<u8>> {
        const RSMB: u32 = 0x5253_4D42;
        let size = unsafe { GetSystemFirmwareTable(RSMB, 0, ptr::null_mut(), 0) };
        if !(8..=1_048_576).contains(&size) {
            return None;
        }

        let mut buffer = vec![0u8; size as usize];
        let written = unsafe { GetSystemFirmwareTable(RSMB, 0, buffer.as_mut_ptr().cast(), size) };
        if written < 8 || written > size {
            return None;
        }
        buffer.truncate(written as usize);

        let table_length = u32::from_le_bytes(buffer[4..8].try_into().ok()?) as usize;
        if table_length > buffer.len().saturating_sub(8) {
            return None;
        }
        Some(buffer[8..8 + table_length].to_vec())
    }

    fn hardware_identity(
        at: &str,
    ) -> (
        Observed<String>,
        Observed<String>,
        Observed<DeviceKind>,
        Observed<bool>,
    ) {
        let Some(table) = smbios_table() else {
            return (
                unavailable(at, "Tabela SMBIOS indisponível."),
                unavailable(at, "Tabela SMBIOS indisponível."),
                unavailable(at, "Tipo de equipamento não identificado via SMBIOS."),
                unavailable(at, "Sem evidência SMBIOS conclusiva de virtualização."),
            );
        };

        let fields = smbios_strings(&table, 1, &[4, 5]).unwrap_or_default();
        let make = fields.first().cloned().unwrap_or_default();
        let model_name = fields.get(1).cloned().unwrap_or_default();

        let manufacturer = if !make.is_empty() && !is_placeholder(&make) {
            observed(
                make.clone(),
                "kernel32!GetSystemFirmwareTable/SMBIOS",
                "Type 1 Manufacturer",
                at,
            )
        } else {
            unavailable(at, "Fabricante não informado na estrutura SMBIOS Type 1.")
        };
        let model = if !model_name.is_empty() && !is_placeholder(&model_name) {
            observed(
                model_name.clone(),
                "kernel32!GetSystemFirmwareTable/SMBIOS",
                "Type 1 Product Name",
                at,
            )
        } else {
            unavailable(at, "Modelo não informado na estrutura SMBIOS Type 1.")
        };

        let vm_text = format!("{make} {model_name}").to_ascii_lowercase();
        let is_vm = [
            "vmware",
            "virtualbox",
            "qemu",
            "kvm",
            "xen",
            "parallels",
            "virtual machine",
            "microsoft corporation virtual",
        ]
        .iter()
        .any(|signature| vm_text.contains(signature));

        let chassis = smbios_byte_field(&table, 3, 5).map(|value| value & 0x7f);
        let kind = if is_vm {
            Some(DeviceKind::VirtualMachine)
        } else {
            chassis.and_then(|value| match value {
                3..=7 | 13 | 15 | 16 | 35 | 36 => Some(DeviceKind::Desktop),
                8..=10 | 14 | 31 | 32 => Some(DeviceKind::Laptop),
                30 => Some(DeviceKind::Tablet),
                17 | 23 => Some(DeviceKind::Server),
                _ => None,
            })
        };
        let device_kind = kind
            .map(|value| {
                observed(
                    value,
                    "kernel32!GetSystemFirmwareTable/SMBIOS",
                    "Type 3 Chassis Type / Type 1 signature",
                    at,
                )
            })
            .unwrap_or_else(|| {
                unavailable(
                    at,
                    "Tipo de equipamento não reconhecido pela estrutura SMBIOS.",
                )
            });
        let virtual_machine = if is_vm {
            observed(
                true,
                "kernel32!GetSystemFirmwareTable/SMBIOS",
                "Type 1 virtual hardware signature",
                at,
            )
        } else {
            unavailable(
                at,
                "Nenhuma assinatura SMBIOS conclusiva de VM; ausência de assinatura não comprova hardware físico.",
            )
        };

        (manufacturer, model, device_kind, virtual_machine)
    }

    fn not_applicable<T>(at: &str, note: &str) -> Observed<T> {
        Observed {
            value: None,
            state: InventoryValueState::NotApplicable,
            confidence: InventoryConfidence::Confirmed,
            source: None,
            collected_at: at.into(),
            note: Some(note.into()),
        }
    }

    fn smbios_string_values(
        table: Option<&[u8]>,
        structure_type: u8,
        indexes: &[usize],
        at: &str,
        unavailable_note: &str,
    ) -> Vec<Observed<String>> {
        let Some(table) = table else {
            return indexes
                .iter()
                .map(|_| unavailable(at, unavailable_note))
                .collect();
        };
        let values = smbios_strings(table, structure_type, indexes).unwrap_or_default();
        indexes
            .iter()
            .enumerate()
            .map(|(index, field)| {
                let value = values.get(index).cloned().unwrap_or_default();
                if value.is_empty() || is_placeholder(&value) {
                    unavailable(
                        at,
                        &format!("Campo SMBIOS Type {structure_type} ({field}) não informado."),
                    )
                } else {
                    observed(
                        value,
                        "kernel32!GetSystemFirmwareTable/SMBIOS",
                        &format!("Type {structure_type} string index field {field}"),
                        at,
                    )
                }
            })
            .collect()
    }

    fn smbios_motherboard_string_values(
        table: Option<&[u8]>,
        indexes: &[usize],
        at: &str,
    ) -> Vec<Observed<String>> {
        let Some(table) = table else {
            return indexes
                .iter()
                .map(|_| unavailable(at, "Tabela SMBIOS indisponível."))
                .collect();
        };
        let values = smbios_motherboard_strings(table, indexes).unwrap_or_default();
        indexes
            .iter()
            .enumerate()
            .map(|(index, field)| {
                let value = values.get(index).cloned().unwrap_or_default();
                if value.is_empty() || is_placeholder(&value) {
                    unavailable(
                        at,
                        &format!("Campo da placa-mãe SMBIOS Type 2 ({field}) não informado ou sem estrutura Board Type 0x0A."),
                    )
                } else {
                    observed(
                        value,
                        "kernel32!GetSystemFirmwareTable/SMBIOS",
                        &format!("Type 2 motherboard string index field {field}"),
                        at,
                    )
                }
            })
            .collect()
    }

    fn firmware_mode(at: &str) -> Observed<FirmwareMode> {
        let mut firmware_type = 0u32;
        if unsafe { GetFirmwareType(&mut firmware_type) } == 0 {
            return unavailable(
                at,
                "GetFirmwareType não conseguiu identificar o modo de inicialização.",
            );
        }
        let (value, member) = match firmware_type {
            1 => (FirmwareMode::Legacy, "FIRMWARE_TYPE_BIOS"),
            2 => (FirmwareMode::Uefi, "FIRMWARE_TYPE_UEFI"),
            _ => return unavailable(at, "O Windows retornou um tipo de firmware desconhecido."),
        };
        observed(value, "kernel32!GetFirmwareType", member, at)
    }

    fn secure_boot_enabled(at: &str, mode: &Observed<FirmwareMode>) -> Observed<bool> {
        match mode.value {
            Some(FirmwareMode::Legacy) => not_applicable(
                at,
                "Secure Boot não se aplica ao modo de inicialização Legacy/BIOS.",
            ),
            Some(FirmwareMode::Uefi) => {
                const SECURE_BOOT_KEY: &str =
                    r"SYSTEM\CurrentControlSet\Control\SecureBoot\State";
                match read_registry_dword(SECURE_BOOT_KEY, "UEFISecureBootEnabled") {
                    Some(0) => observed(
                        false,
                        "Windows Registry",
                        "UEFISecureBootEnabled",
                        at,
                    ),
                    Some(1) => observed(
                        true,
                        "Windows Registry",
                        "UEFISecureBootEnabled",
                        at,
                    ),
                    Some(_) => unavailable(
                        at,
                        "O Registro retornou um valor inválido para UEFISecureBootEnabled.",
                    ),
                    None => unavailable(
                        at,
                        "O estado do Secure Boot não está disponível no Registro do Windows.",
                    ),
                }
            }
            _ => unavailable(
                at,
                "Não foi possível determinar o estado do Secure Boot sem identificar o modo de firmware.",
            ),
        }
    }

    fn unavailable_tpm(at: &str, note: &str) -> TpmInfo {
        TpmInfo {
            present: unavailable(at, note),
            ready: unavailable(at, note),
            enabled: unavailable(at, note),
            activated: unavailable(at, note),
            spec_version: unavailable(at, note),
            manufacturer: unavailable(at, note),
        }
    }

    fn not_applicable_tpm(at: &str) -> TpmInfo {
        let note = "Campo não aplicável porque nenhum TPM foi detectado.";
        TpmInfo {
            present: observed(false, "WMI/Win32_Tpm", "instância ausente", at),
            ready: not_applicable(at, note),
            enabled: not_applicable(at, note),
            activated: not_applicable(at, note),
            spec_version: not_applicable(at, note),
            manufacturer: not_applicable(at, note),
        }
    }

    fn tpm_manufacturer_id(value: u32) -> Option<String> {
        if value == 0 {
            return None;
        }
        let bytes = value.to_be_bytes();
        let text: String = bytes
            .into_iter()
            .take_while(|byte| *byte != 0)
            .map(char::from)
            .collect();
        (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_graphic())).then_some(text)
    }

    fn collect_tpm(at: &str) -> (TpmInfo, Option<String>) {
        use ::windows::core::{w, BSTR, PCWSTR};
        use ::windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize,
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
        };
        use ::windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
        use ::windows::Win32::System::Variant::VARIANT;
        use ::windows::Win32::System::Wmi::{
            IEnumWbemClassObject, IWbemClassObject, IWbemLocator, WbemLocator,
            WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE,
            WBEM_INFINITE,
        };

        fn property_bool(object: &IWbemClassObject, name: PCWSTR) -> Option<bool> {
            let mut value = VARIANT::default();
            unsafe { object.Get(name, 0, &mut value, None, None) }.ok()?;
            bool::try_from(&value).ok()
        }

        fn property_u32(object: &IWbemClassObject, name: PCWSTR) -> Option<u32> {
            let mut value = VARIANT::default();
            unsafe { object.Get(name, 0, &mut value, None, None) }.ok()?;
            u32::try_from(&value).ok()
        }

        fn property_string(object: &IWbemClassObject, name: PCWSTR) -> Option<String> {
            let mut value = VARIANT::default();
            unsafe { object.Get(name, 0, &mut value, None, None) }.ok()?;
            let value = BSTR::try_from(&value).ok()?.to_string();
            let value = value.trim().to_string();
            (!value.is_empty() && !value.eq_ignore_ascii_case("not supported")).then_some(value)
        }

        let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let initialized_here = init.is_ok();
        let apartment_already_initialized = init.0 == 0x80010106u32 as i32;

        if !initialized_here && !apartment_already_initialized {
            return (
                unavailable_tpm(
                    at,
                    "Não foi possível inicializar COM para consultar o provedor nativo Win32_Tpm.",
                ),
                Some(format!(
                    "Falha ao inicializar COM para consulta do TPM: {init:?}"
                )),
            );
        }

        let result = (|| -> Result<TpmInfo, String> {
            let locator: IWbemLocator =
                unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER) }
                    .map_err(|error| format!("CoCreateInstance(WbemLocator): {error}"))?;

            let namespace = BSTR::from("ROOT\\CIMV2\\Security\\MicrosoftTpm");
            let empty = BSTR::new();
            let services = unsafe {
                locator.ConnectServer(&namespace, &empty, &empty, &empty, 0, &empty, None)
            }
            .map_err(|error| format!("ConnectServer(Win32_Tpm): {error}"))?;

            unsafe {
                CoSetProxyBlanket(
                    &services,
                    RPC_C_AUTHN_WINNT,
                    RPC_C_AUTHZ_NONE,
                    None,
                    RPC_C_AUTHN_LEVEL_CALL,
                    RPC_C_IMP_LEVEL_IMPERSONATE,
                    None,
                    EOAC_NONE,
                )
            }
            .map_err(|error| format!("CoSetProxyBlanket(Win32_Tpm): {error}"))?;

            let language = BSTR::from("WQL");
            let query = BSTR::from(
                "SELECT __PATH, __RELPATH, IsEnabled_InitialValue, IsActivated_InitialValue, SpecVersion, ManufacturerId FROM Win32_Tpm",
            );
            let enumerator: IEnumWbemClassObject = unsafe {
                services.ExecQuery(
                    &language,
                    &query,
                    WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                    None,
                )
            }
            .map_err(|error| format!("ExecQuery(Win32_Tpm): {error}"))?;

            let mut objects = [None];
            let mut returned = 0;
            unsafe {
                let status = enumerator.Next(WBEM_INFINITE, &mut objects, &mut returned);
                if status.is_err() {
                    return Err(format!("IEnumWbemClassObject::Next: {status:?}"));
                }
            }

            if returned == 0 {
                return Ok(not_applicable_tpm(at));
            }

            let object = objects[0]
                .as_ref()
                .ok_or_else(|| "O provedor Win32_Tpm retornou uma instância vazia.".to_string())?;

            let enabled = property_bool(object, w!("IsEnabled_InitialValue"))
                .map(|value| observed(value, "WMI/Win32_Tpm", "IsEnabled_InitialValue", at))
                .unwrap_or_else(|| {
                    unavailable(
                        at,
                        "O provedor Win32_Tpm não retornou IsEnabled_InitialValue.",
                    )
                });
            let activated = property_bool(object, w!("IsActivated_InitialValue"))
                .map(|value| observed(value, "WMI/Win32_Tpm", "IsActivated_InitialValue", at))
                .unwrap_or_else(|| {
                    unavailable(
                        at,
                        "O provedor Win32_Tpm não retornou IsActivated_InitialValue.",
                    )
                });
            let spec_version = property_string(object, w!("SpecVersion"))
                .map(|value| observed(value, "WMI/Win32_Tpm", "SpecVersion", at))
                .unwrap_or_else(|| {
                    unavailable(at, "A versão da especificação não foi informada pelo TPM.")
                });
            let manufacturer = property_u32(object, w!("ManufacturerId"))
                .and_then(tpm_manufacturer_id)
                .map(|value| observed(value, "WMI/Win32_Tpm", "ManufacturerId", at))
                .unwrap_or_else(|| {
                    unavailable(
                        at,
                        "O identificador do fabricante do TPM não foi informado.",
                    )
                });

            let ready_result = (|| -> Result<bool, String> {
                let object_path = property_string(object, w!("__PATH"))
                    .or_else(|| {
                        property_string(object, w!("__RELPATH")).map(|relative_path| {
                            format!("ROOT\\CIMV2\\Security\\MicrosoftTpm:{relative_path}")
                        })
                    })
                    .ok_or_else(|| {
                        "O provedor não retornou __PATH nem __RELPATH para a instância Win32_Tpm."
                            .to_string()
                    })?;

                let path = BSTR::from(object_path.as_str());
                let method = BSTR::from("IsReady");
                let mut output: Option<IWbemClassObject> = None;
                unsafe {
                    services.ExecMethod(
                        &path,
                        &method,
                        WBEM_GENERIC_FLAG_TYPE(0),
                        None,
                        None,
                        Some(&mut output),
                        None,
                    )
                }
                .map_err(|error| format!("ExecMethod(Win32_Tpm::IsReady): {error}"))?;

                let output = output.ok_or_else(|| {
                    "ExecMethod(Win32_Tpm::IsReady) não retornou objeto de saída.".to_string()
                })?;
                let return_value = property_u32(&output, w!("ReturnValue")).ok_or_else(|| {
                    "O método IsReady não retornou o campo ReturnValue.".to_string()
                })?;
                if return_value != 0 {
                    return Err(format!(
                        "Win32_Tpm::IsReady retornou código WMI {return_value}."
                    ));
                }

                property_bool(&output, w!("IsReady")).ok_or_else(|| {
                    "O método IsReady foi executado, mas não retornou o campo booleano IsReady."
                        .to_string()
                })
            })();

            let ready = match ready_result {
                Ok(value) => observed(value, "WMI/Win32_Tpm::IsReady", "IsReady", at),
                Err(error) => unavailable(
                    at,
                    &format!("Não foi possível consultar Win32_Tpm::IsReady: {error}"),
                ),
            };

            Ok(TpmInfo {
                present: observed(true, "WMI/Win32_Tpm", "instância detectada", at),
                ready,
                enabled,
                activated,
                spec_version,
                manufacturer,
            })
        })();

        if initialized_here {
            unsafe { CoUninitialize() };
        }
        match result {
            Ok(info) => {
                let warning = if [
                    info.ready.state,
                    info.enabled.state,
                    info.activated.state,
                    info.spec_version.state,
                    info.manufacturer.state,
                ]
                .iter()
                .any(|state| *state == InventoryValueState::Unavailable)
                {
                    Some(
                        "O TPM foi detectado, mas alguns atributos não puderam ser consultados."
                            .into(),
                    )
                } else {
                    None
                };
                (info, warning)
            }
            Err(error) => (
                unavailable_tpm(at, "A consulta nativa ao provedor Win32_Tpm falhou."),
                Some(error),
            ),
        }
    }

    #[derive(Default)]
    struct SmbiosCpu {
        socket: Option<String>,
        manufacturer: Option<String>,
        version: Option<String>,
        processor_id: Option<String>,
        max_clock_mhz: Option<u64>,
        physical_cores: Option<u32>,
        logical_processors: Option<u32>,
        l1_cache_bytes: Option<u64>,
        l2_cache_bytes: Option<u64>,
        l3_cache_bytes: Option<u64>,
    }

    fn smbios_records(table: &[u8]) -> Vec<(u8, Vec<u8>, Vec<String>)> {
        let mut records = Vec::new();
        let mut offset = 0usize;
        while offset.checked_add(4).is_some_and(|end| end <= table.len()) {
            let kind = table[offset];
            let length = table[offset + 1] as usize;
            if length < 4
                || offset
                    .checked_add(length)
                    .is_none_or(|end| end > table.len())
            {
                break;
            }
            if kind == 127 {
                break;
            }
            let strings_start = offset + length;
            let Some(relative_end) = table[strings_start..]
                .windows(2)
                .position(|pair| pair == [0, 0])
            else {
                break;
            };
            let strings_end = strings_start + relative_end;
            let strings = if strings_end == strings_start {
                Vec::new()
            } else {
                table[strings_start..strings_end]
                    .split(|byte| *byte == 0)
                    .map(|value| String::from_utf8_lossy(value).trim().to_string())
                    .collect()
            };
            records.push((kind, table[offset..offset + length].to_vec(), strings));
            offset = strings_end + 2;
        }
        records
    }

    fn smbios_record_string(record: &[u8], strings: &[String], field: usize) -> Option<String> {
        let index = *record.get(field)? as usize;
        if index == 0 {
            return None;
        }
        strings
            .get(index - 1)
            .filter(|value| !value.is_empty() && !is_placeholder(value))
            .cloned()
    }

    fn smbios_u16(record: &[u8], offset: usize) -> Option<u16> {
        Some(u16::from_le_bytes([
            *record.get(offset)?,
            *record.get(offset + 1)?,
        ]))
    }

    fn smbios_cache_size(record: &[u8]) -> Option<u64> {
        let encoded = smbios_u16(record, 0x09)?;
        if encoded != 0 && encoded != 0xffff {
            let size = (encoded & 0x7fff) as u64;
            return Some(if encoded & 0x8000 == 0 {
                size * 1024
            } else {
                size * 64 * 1024
            });
        }
        if record.len() >= 0x1b {
            let extended = u32::from_le_bytes(record[0x17..0x1b].try_into().ok()?);
            if extended != 0 && extended != u32::MAX {
                return Some(extended as u64);
            }
        }
        None
    }

    fn smbios_cpu_records(table: &[u8]) -> Vec<SmbiosCpu> {
        let records = smbios_records(table);
        let caches: std::collections::HashMap<u16, (u8, u64)> = records
            .iter()
            .filter(|(kind, _, _)| *kind == 7)
            .filter_map(|(_, record, _)| {
                let handle = smbios_u16(record, 0x02)?;
                let level = (record.get(0x05).copied()? >> 5) & 0x07;
                let size = smbios_cache_size(record)?;
                Some((handle, (level, size)))
            })
            .collect();

        records
            .iter()
            .filter(|(kind, _, _)| *kind == 4)
            .map(|(_, record, strings)| {
                let cache_size = |offset: usize, wanted_level: u8| -> Option<u64> {
                    let handle = smbios_u16(record, offset)?;
                    caches
                        .get(&handle)
                        .filter(|(level, _)| *level == wanted_level)
                        .map(|(_, size)| *size)
                };
                let core_count = record
                    .get(0x23)
                    .copied()
                    .filter(|value| *value != 0 && *value != 0xff)
                    .map(u32::from)
                    .or_else(|| {
                        (record.len() >= 0x2c)
                            .then(|| u16::from_le_bytes([record[0x2a], record[0x2b]]) as u32)
                            .filter(|value| *value != 0 && *value != 0xffff)
                    });
                let thread_count = record
                    .get(0x25)
                    .copied()
                    .filter(|value| *value != 0 && *value != 0xff)
                    .map(u32::from)
                    .or_else(|| {
                        (record.len() >= 0x30)
                            .then(|| u16::from_le_bytes([record[0x2e], record[0x2f]]) as u32)
                            .filter(|value| *value != 0 && *value != 0xffff)
                    });
                let max_clock = smbios_u16(record, 0x14)
                    .filter(|value| *value != 0 && *value != 0xffff)
                    .map(u64::from);
                let processor_id = if record.len() >= 0x10 {
                    Some(
                        record[0x08..0x10]
                            .iter()
                            .rev()
                            .map(|byte| format!("{byte:02X}"))
                            .collect::<Vec<_>>()
                            .join(""),
                    )
                } else {
                    None
                };
                SmbiosCpu {
                    socket: smbios_record_string(record, strings, 0x04),
                    manufacturer: smbios_record_string(record, strings, 0x07),
                    version: smbios_record_string(record, strings, 0x10),
                    processor_id,
                    max_clock_mhz: max_clock,
                    physical_cores: core_count,
                    logical_processors: thread_count,
                    l1_cache_bytes: cache_size(0x1a, 1),
                    l2_cache_bytes: cache_size(0x1c, 2),
                    l3_cache_bytes: cache_size(0x1e, 3),
                }
            })
            .collect()
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    fn cpuid_cpu_identity() -> (Option<String>, Option<String>, Vec<CpuInstructionSet>, bool) {
        #[cfg(target_arch = "x86")]
        use std::arch::x86::{__cpuid, __cpuid_count};
        #[cfg(target_arch = "x86_64")]
        use std::arch::x86_64::{__cpuid, __cpuid_count};

        let basic = unsafe { __cpuid(0) };
        let vendor = [
            basic.ebx.to_le_bytes(),
            basic.edx.to_le_bytes(),
            basic.ecx.to_le_bytes(),
        ]
        .concat();
        let vendor = String::from_utf8_lossy(&vendor).trim().to_string();

        let extended = unsafe { __cpuid(0x8000_0000) }.eax;
        let brand = if extended >= 0x8000_0004 {
            let mut bytes = Vec::with_capacity(48);
            for leaf in 0x8000_0002..=0x8000_0004 {
                let value = unsafe { __cpuid(leaf) };
                bytes.extend_from_slice(&value.eax.to_le_bytes());
                bytes.extend_from_slice(&value.ebx.to_le_bytes());
                bytes.extend_from_slice(&value.ecx.to_le_bytes());
                bytes.extend_from_slice(&value.edx.to_le_bytes());
            }
            let value = String::from_utf8_lossy(&bytes)
                .trim_matches(char::from(0))
                .trim()
                .to_string();
            (!value.is_empty()).then_some(value)
        } else {
            None
        };

        let mut sets = Vec::new();
        let leaf1 = unsafe { __cpuid(1) };
        let ecx = leaf1.ecx;
        let edx = leaf1.edx;
        if edx & (1 << 23) != 0 {
            sets.push(CpuInstructionSet::Mmx);
        }
        if edx & (1 << 25) != 0 {
            sets.push(CpuInstructionSet::Sse);
        }
        if edx & (1 << 26) != 0 {
            sets.push(CpuInstructionSet::Sse2);
        }
        if ecx & (1 << 0) != 0 {
            sets.push(CpuInstructionSet::Sse3);
        }
        if ecx & (1 << 9) != 0 {
            sets.push(CpuInstructionSet::Ssse3);
        }
        if ecx & (1 << 19) != 0 {
            sets.push(CpuInstructionSet::Sse41);
        }
        if ecx & (1 << 20) != 0 {
            sets.push(CpuInstructionSet::Sse42);
        }
        if ecx & (1 << 25) != 0 {
            sets.push(CpuInstructionSet::Aes);
        }
        if ecx & (1 << 28) != 0 {
            sets.push(CpuInstructionSet::Avx);
        }
        if ecx & (1 << 12) != 0 {
            sets.push(CpuInstructionSet::Fma);
        }
        if ecx & (1 << 29) != 0 {
            sets.push(CpuInstructionSet::F16c);
        }
        let mut virtualization = ecx & (1 << 5) != 0;
        if basic.eax >= 7 {
            let leaf7 = unsafe { __cpuid_count(7, 0) };
            if leaf7.ebx & (1 << 5) != 0 {
                sets.push(CpuInstructionSet::Avx2);
            }
            if leaf7.ebx & (1 << 3) != 0 {
                sets.push(CpuInstructionSet::Bmi1);
            }
            if leaf7.ebx & (1 << 8) != 0 {
                sets.push(CpuInstructionSet::Bmi2);
            }
            if leaf7.ebx & (1 << 16) != 0 {
                sets.push(CpuInstructionSet::Avx512F);
            }
            if leaf7.ebx & (1 << 29) != 0 {
                sets.push(CpuInstructionSet::Sha);
            }
        }
        if extended >= 0x8000_0001 {
            let ext1 = unsafe { __cpuid(0x8000_0001) };
            virtualization |= ext1.ecx & (1 << 2) != 0;
        }
        (Some(vendor), brand, sets, virtualization)
    }

    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    fn cpuid_cpu_identity() -> (Option<String>, Option<String>, Vec<CpuInstructionSet>, bool) {
        (None, None, Vec::new(), false)
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct CpuCacheSizes {
        l1_bytes: Option<u64>,
        l2_bytes: Option<u64>,
        l3_bytes: Option<u64>,
    }

    fn cache_sizes_from_cpuid(
        entries: &[(u32, u32, u32)],
        logical_processors: Option<u32>,
    ) -> CpuCacheSizes {
        let mut sizes = CpuCacheSizes::default();

        for &(eax, ebx, ecx) in entries {
            let cache_type = eax & 0x1f;
            if cache_type == 0 {
                break;
            }

            let level = (eax >> 5) & 0x07;
            let sharing_logical = ((eax >> 14) & 0x0fff).saturating_add(1);
            let line_size = (ebx & 0x0fff).saturating_add(1) as u64;
            let partitions = ((ebx >> 12) & 0x03ff).saturating_add(1) as u64;
            let ways = ((ebx >> 22) & 0x03ff).saturating_add(1) as u64;
            let sets = (ecx as u64).saturating_add(1);

            let Some(instance_size) = line_size
                .checked_mul(partitions)
                .and_then(|value| value.checked_mul(ways))
                .and_then(|value| value.checked_mul(sets))
            else {
                continue;
            };

            let instances = logical_processors
                .map(|count| count.div_ceil(sharing_logical.max(1)))
                .unwrap_or(1) as u64;
            let total_size = instance_size.saturating_mul(instances);

            let target = match (level, cache_type) {
                (1, 1..=3) => &mut sizes.l1_bytes,
                (2, 1..=3) => &mut sizes.l2_bytes,
                (3, 1..=3) => &mut sizes.l3_bytes,
                _ => continue,
            };
            *target = Some(target.unwrap_or(0).saturating_add(total_size));
        }

        sizes
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    fn cpuid_cpu_cache_sizes(logical_processors: Option<u32>) -> CpuCacheSizes {
        #[cfg(target_arch = "x86")]
        use std::arch::x86::{__cpuid, __cpuid_count};
        #[cfg(target_arch = "x86_64")]
        use std::arch::x86_64::{__cpuid, __cpuid_count};

        let basic = unsafe { __cpuid(0) };
        let vendor = [
            basic.ebx.to_le_bytes(),
            basic.edx.to_le_bytes(),
            basic.ecx.to_le_bytes(),
        ]
        .concat();
        let vendor = String::from_utf8_lossy(&vendor);
        let extended_max = unsafe { __cpuid(0x8000_0000) }.eax;

        let leaf = if vendor == "AuthenticAMD" && extended_max >= 0x8000_001d {
            0x8000_001d
        } else if basic.eax >= 4 {
            4
        } else {
            return CpuCacheSizes::default();
        };

        let mut entries = Vec::new();
        for subleaf in 0..32 {
            let value = unsafe { __cpuid_count(leaf, subleaf) };
            if value.eax & 0x1f == 0 {
                break;
            }
            entries.push((value.eax, value.ebx, value.ecx));
        }

        cache_sizes_from_cpuid(&entries, logical_processors)
    }

    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    fn cpuid_cpu_cache_sizes(_logical_processors: Option<u32>) -> CpuCacheSizes {
        CpuCacheSizes::default()
    }

    pub(super) fn collect_cpu_category() -> Result<CategoryCollection<CpuCategory>, String> {
        let started = Instant::now();
        let started_at = now_utc().ok_or_else(|| {
            "Não foi possível obter o horário UTC para iniciar a coleta da CPU.".to_string()
        })?;
        let table = smbios_table();
        let smbios_processors = table.as_deref().map(smbios_cpu_records).unwrap_or_default();
        let (cpuid_vendor, cpuid_brand, instruction_sets, virtualization_supported) =
            cpuid_cpu_identity();

        let mut system_info = std::mem::MaybeUninit::<SystemInfo>::zeroed();
        unsafe { GetNativeSystemInfo(system_info.as_mut_ptr()) };
        let system_info = unsafe { system_info.assume_init() };
        let (architecture, architecture_member) = match system_info.processor_architecture {
            0 => (CpuArchitecture::X86, "PROCESSOR_ARCHITECTURE_INTEL"),
            9 => (CpuArchitecture::X64, "PROCESSOR_ARCHITECTURE_AMD64"),
            5 => (CpuArchitecture::Arm, "PROCESSOR_ARCHITECTURE_ARM"),
            12 => (CpuArchitecture::Arm64, "PROCESSOR_ARCHITECTURE_ARM64"),
            6 => (CpuArchitecture::Itanium, "PROCESSOR_ARCHITECTURE_IA64"),
            _ => (CpuArchitecture::Unknown, "PROCESSOR_ARCHITECTURE_UNKNOWN"),
        };
        let logical_count =
            (system_info.number_of_processors > 0).then_some(system_info.number_of_processors);
        let cpuid_caches = cpuid_cpu_cache_sizes(logical_count);

        let processors = if smbios_processors.is_empty() {
            vec![SmbiosCpu::default()]
        } else {
            smbios_processors
        };
        let mut results = Vec::with_capacity(processors.len());
        for smbios in processors {
            let name = cpuid_brand.clone().or_else(|| smbios.version.clone());
            let manufacturer = cpuid_vendor.clone().or_else(|| smbios.manufacturer.clone());
            let physical_cores = smbios.physical_cores;
            let logical_processors = smbios.logical_processors.or(logical_count);
            let field = |value: Option<String>, member: &str, note: &str| {
                value
                    .map(|value| observed(value, "CPUID/SMBIOS", member, &started_at))
                    .unwrap_or_else(|| unavailable(&started_at, note))
            };
            let number = |value: Option<u64>, member: &str, note: &str| {
                value
                    .map(|value| observed(value, "SMBIOS Type 4", member, &started_at))
                    .unwrap_or_else(|| unavailable(&started_at, note))
            };
            let cache_number =
                |cpuid_value: Option<u64>, smbios_value: Option<u64>, member: &str, note: &str| {
                    if let Some(value) = cpuid_value {
                        observed(
                            value,
                            "CPUID deterministic cache parameters",
                            member,
                            &started_at,
                        )
                    } else if let Some(value) = smbios_value {
                        observed(value, "SMBIOS Type 4/7", member, &started_at)
                    } else {
                        unavailable(&started_at, note)
                    }
                };
            let count = |value: Option<u32>, member: &str, note: &str| {
                value
                    .map(|value| {
                        observed(
                            value,
                            "SMBIOS Type 4 / kernel32!GetNativeSystemInfo",
                            member,
                            &started_at,
                        )
                    })
                    .unwrap_or_else(|| unavailable(&started_at, note))
            };
            let virtualization =
                observed(virtualization_supported, "CPUID", "VMX/SVM", &started_at);
            let firmware_enabled = unsafe { IsProcessorFeaturePresent(21) } != 0;
            let info = ProcessorInfo {
                name: field(
                    name,
                    "processor_brand_string",
                    "Nome do processador não informado por CPUID ou SMBIOS.",
                ),
                manufacturer: field(
                    manufacturer,
                    "vendor_id",
                    "Fabricante não informado por CPUID ou SMBIOS.",
                ),
                processor_id: field(
                    smbios.processor_id,
                    "Processor ID",
                    "Identificador do processador não informado pelo SMBIOS Type 4.",
                ),
                socket: field(
                    smbios.socket,
                    "Socket Designation",
                    "Soquete não informado pelo SMBIOS Type 4.",
                ),
                architecture: observed(
                    architecture.clone(),
                    "kernel32!GetNativeSystemInfo",
                    architecture_member,
                    &started_at,
                ),
                physical_cores: count(
                    physical_cores,
                    "Core Count",
                    "Quantidade de núcleos físicos não informada pelo SMBIOS Type 4.",
                ),
                logical_processors: count(
                    logical_processors,
                    "Thread Count / NumberOfProcessors",
                    "Quantidade de processadores lógicos não informada.",
                ),
                max_clock_mhz: number(
                    smbios.max_clock_mhz,
                    "Max Speed",
                    "Clock máximo não informado pelo SMBIOS Type 4.",
                ),
                l1_cache_bytes: cache_number(
                    cpuid_caches.l1_bytes,
                    smbios.l1_cache_bytes,
                    "L1 data + instruction caches",
                    "Cache L1 não informado por CPUID ou SMBIOS.",
                ),
                l2_cache_bytes: cache_number(
                    cpuid_caches.l2_bytes,
                    smbios.l2_cache_bytes,
                    "L2 cache capacity",
                    "Cache L2 não informado por CPUID ou SMBIOS.",
                ),
                l3_cache_bytes: cache_number(
                    cpuid_caches.l3_bytes,
                    smbios.l3_cache_bytes,
                    "L3 cache capacity",
                    "Cache L3 não informado por CPUID ou SMBIOS.",
                ),
                virtualization_supported: virtualization,
                virtualization_firmware_enabled: observed(
                    firmware_enabled,
                    "kernel32!IsProcessorFeaturePresent",
                    "PF_VIRT_FIRMWARE_ENABLED",
                    &started_at,
                ),
                instruction_sets: observed(
                    instruction_sets.clone(),
                    "CPUID",
                    "processor feature flags",
                    &started_at,
                ),
            };
            info.validate()?;
            results.push(info);
        }

        let warnings = if table.is_none() {
            vec!["Tabela SMBIOS indisponível; socket, caches, clock máximo e contagem física podem não ser informados.".into()]
        } else if results.iter().any(|processor| {
            processor.physical_cores.value.is_none() || processor.max_clock_mhz.value.is_none()
        }) {
            vec!["Alguns atributos da CPU não foram informados pelo firmware SMBIOS.".into()]
        } else {
            Vec::new()
        };

        let collection = CategoryCollection {
            state: InventoryValueState::Available,
            started_at: started_at.clone(),
            finished_at: now_utc().unwrap_or(started_at),
            duration_ms: started.elapsed().as_millis().max(1).min(u64::MAX as u128) as u64,
            data: Some(CpuCategory {
                processors: results,
            }),
            issues: Vec::<InventoryIssue>::new(),
            warnings,
        };
        collection.validate()?;
        Ok(collection)
    }

    fn smbios_memory_type(code: u8) -> MemoryTechnology {
        // Valores brutos do campo Memory Type da estrutura SMBIOS Type 17.
        match code {
            18 => MemoryTechnology::Ddr,
            19 | 20 => MemoryTechnology::Ddr2,
            24 => MemoryTechnology::Ddr3,
            26 => MemoryTechnology::Ddr4,
            29 => MemoryTechnology::Lpddr3,
            30 => MemoryTechnology::Lpddr4,
            34 => MemoryTechnology::Ddr5,
            35 => MemoryTechnology::Lpddr5,
            // Tipos sem variante equivalente no contrato, como HBM3, permanecem Unknown.
            _ => MemoryTechnology::Unknown,
        }
    }

    fn smbios_memory_form_factor(code: u8) -> MemoryFormFactor {
        match code {
            8 => MemoryFormFactor::Dimm,
            12 => MemoryFormFactor::Sodimm,
            // SMBIOS define 13 como SRIMM e 14 como FB-DIMM; o contrato
            // atual não possui variantes específicas para esses formatos.
            13 | 14 => MemoryFormFactor::Unknown,
            10 => MemoryFormFactor::RowOfChips,
            0 | 1 => MemoryFormFactor::Unknown,
            _ => MemoryFormFactor::Unknown,
        }
    }

    fn smbios_memory_capacity(record: &[u8]) -> Option<u64> {
        let size = smbios_u16(record, 0x0c)?;
        match size {
            0 | 0xffff => None,
            0x7fff => {
                let extended = u32::from_le_bytes(record.get(0x1c..0x20)?.try_into().ok()?);
                let megabytes = (extended & 0x7fff_ffff) as u64;
                (megabytes > 0).then_some(megabytes * 1024 * 1024)
            }
            value if value & 0x8000 != 0 => Some(((value & 0x7fff) as u64) * 1024),
            value => Some((value as u64) * 1024 * 1024),
        }
    }

    fn smbios_memory_speed(
        record: &[u8],
        legacy_offset: usize,
        extended_offset: usize,
    ) -> Option<u64> {
        let legacy = smbios_u16(record, legacy_offset)
            .filter(|value| *value != 0 && *value != 0xffff)
            .map(u64::from);
        legacy.or_else(|| {
            let extended = u32::from_le_bytes(
                record
                    .get(extended_offset..extended_offset + 4)?
                    .try_into()
                    .ok()?,
            );
            (extended > 0 && extended != u32::MAX).then_some(extended as u64)
        })
    }

    fn collect_memory_module(
        record: &[u8],
        strings: &[String],
        at: &str,
    ) -> Option<MemoryModuleInfo> {
        let encoded_size = smbios_u16(record, 0x0c)?;
        // Size zero representa um slot vazio; 0xFFFF significa tamanho desconhecido.
        if encoded_size == 0 {
            return None;
        }
        let capacity = smbios_memory_capacity(record);
        let text = |offset: usize, member: &str| {
            smbios_record_string(record, strings, offset)
                .map(|value| observed(value, "SMBIOS Type 17", member, at))
                .unwrap_or_else(|| {
                    unavailable(at, &format!("{member} não informado pelo firmware."))
                })
        };
        let number = |value: Option<u64>, member: &str| {
            value
                .map(|value| observed(value, "SMBIOS Type 17", member, at))
                .unwrap_or_else(|| {
                    unavailable(at, &format!("{member} não informado pelo firmware."))
                })
        };
        let memory_type = record
            .get(0x12)
            .copied()
            .filter(|value| *value != 0 && *value != 0xff)
            .map(|value| {
                observed(
                    smbios_memory_type(value),
                    "SMBIOS Type 17",
                    "MemoryType",
                    at,
                )
            })
            .unwrap_or_else(|| unavailable(at, "Tipo de memória não informado pelo firmware."));
        let raw_memory_type = record
            .get(0x12)
            .copied()
            .filter(|value| *value != 0 && *value != 0xff)
            .map(|value| observed(value as u16, "SMBIOS Type 17", "MemoryType", at))
            .unwrap_or_else(|| unavailable(at, "Código SMBIOS do tipo de memória indisponível."));
        let form_factor = record
            .get(0x0e)
            .copied()
            .filter(|value| *value != 0xff)
            .and_then(|value| {
                let form_factor = smbios_memory_form_factor(value);
                (form_factor != MemoryFormFactor::Unknown).then_some(form_factor)
            })
            .map(|form_factor| observed(form_factor, "SMBIOS Type 17", "FormFactor", at))
            .unwrap_or_else(|| {
                unavailable(
                    at,
                    "Formato do módulo não informado ou não reconhecido pelo firmware.",
                )
            });
        let voltage = smbios_u16(record, 0x26)
            .filter(|value| *value > 0 && *value != 0xffff)
            .map(u32::from);
        let cas_latency = unavailable(
            at,
            "O SMBIOS Type 17 e as APIs nativas consultadas não fornecem timings CAS.",
        );
        let xmp_expo = unavailable(
            at,
            "Perfis XMP/EXPO exigem leitura específica do SPD; não são inferidos pelo inventário.",
        );

        Some(MemoryModuleInfo {
            locator: text(0x10, "DeviceLocator"),
            bank_label: text(0x11, "BankLocator"),
            capacity_bytes: capacity
                .map(|value| observed(value, "SMBIOS Type 17", "Size", at))
                .unwrap_or_else(|| {
                    unavailable(at, "Capacidade do módulo não informada pelo firmware.")
                }),
            manufacturer: text(0x17, "Manufacturer"),
            part_number: text(0x1a, "PartNumber"),
            memory_type,
            form_factor,
            configured_speed_mhz: number(
                smbios_memory_speed(record, 0x20, 0x58),
                "ConfiguredMemorySpeed",
            ),
            smbios_speed_mhz: number(smbios_memory_speed(record, 0x15, 0x54), "Speed"),
            data_width_bits: smbios_u16(record, 0x0a)
                .filter(|value| *value > 0 && *value != 0xffff)
                .map(|value| observed(value as u32, "SMBIOS Type 17", "DataWidth", at))
                .unwrap_or_else(|| {
                    unavailable(at, "Largura de dados não informada pelo firmware.")
                }),
            total_width_bits: smbios_u16(record, 0x08)
                .filter(|value| *value > 0 && *value != 0xffff)
                .map(|value| observed(value as u32, "SMBIOS Type 17", "TotalWidth", at))
                .unwrap_or_else(|| unavailable(at, "Largura total não informada pelo firmware.")),
            configured_voltage_mv: voltage
                .map(|value| observed(value, "SMBIOS Type 17", "ConfiguredVoltage", at))
                .unwrap_or_else(|| {
                    unavailable(at, "Tensão configurada não informada pelo firmware.")
                }),
            cas_latency,
            xmp_expo_max_speed_mhz: xmp_expo,
            raw_smbios_memory_type: raw_memory_type,
        })
    }

    pub(super) fn collect_memory_category() -> Result<CategoryCollection<MemoryCategory>, String> {
        let started = Instant::now();
        let started_at = now_utc().ok_or_else(|| {
            "Não foi possível obter o horário UTC para iniciar a coleta da RAM.".to_string()
        })?;

        let mut status = MemoryStatusEx {
            length: std::mem::size_of::<MemoryStatusEx>() as u32,
            memory_load: 0,
            total_phys: 0,
            avail_phys: 0,
            total_page_file: 0,
            avail_page_file: 0,
            total_virtual: 0,
            avail_virtual: 0,
            avail_extended_virtual: 0,
        };
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 || status.total_phys == 0 {
            return Err("GlobalMemoryStatusEx não retornou informações válidas de memória.".into());
        }

        let table = smbios_table();
        let records = table.as_deref().map(smbios_records).unwrap_or_default();
        let slot_count = records
            .iter()
            .filter(|(kind, _, _)| *kind == 16)
            .filter_map(|(_, record, _)| smbios_u16(record, 0x0d))
            .filter(|count| *count != 0xffff)
            .try_fold(0u32, |total, count| total.checked_add(count as u32));

        let modules: Vec<MemoryModuleInfo> = records
            .iter()
            .filter(|(kind, _, _)| *kind == 17)
            .filter_map(|(_, record, strings)| collect_memory_module(record, strings, &started_at))
            .collect();

        let physical = |value: u64, member: &str| {
            observed(value, "kernel32!GlobalMemoryStatusEx", member, &started_at)
        };
        let reported_slot_count = slot_count
            .map(|value| {
                observed(
                    value,
                    "SMBIOS Type 16",
                    "NumberOfMemoryDevices",
                    &started_at,
                )
            })
            .unwrap_or_else(|| {
                unavailable(
                    &started_at,
                    "Quantidade de slots não informada pela estrutura SMBIOS Type 16.",
                )
            });

        let mut warnings = Vec::new();
        if table.is_none() {
            warnings.push(
                "Tabela SMBIOS indisponível; módulos e slots físicos podem não ser identificados."
                    .into(),
            );
        } else if modules.is_empty() {
            warnings.push(
                "O Windows informou a memória total, mas o firmware não forneceu módulos SMBIOS Type 17 válidos."
                    .into(),
            );
        }
        if modules
            .iter()
            .any(|module| module.capacity_bytes.value.is_none())
        {
            warnings.push(
                "Um ou mais módulos foram identificados sem capacidade informada pelo firmware."
                    .into(),
            );
        }

        if modules.iter().any(|module| {
            matches!(
                (module.data_width_bits.value, module.total_width_bits.value),
                (Some(data), Some(total)) if total < data
            )
        }) {
            warnings.push(
                "O firmware informou largura total inferior à largura de dados em um ou mais módulos."
                    .into(),
            );
        }

        let data = MemoryCategory {
            total_physical_bytes: physical(status.total_phys, "ullTotalPhys"),
            available_physical_bytes: physical(status.avail_phys, "ullAvailPhys"),
            total_virtual_bytes: physical(status.total_virtual, "ullTotalVirtual"),
            available_virtual_bytes: physical(status.avail_virtual, "ullAvailVirtual"),
            commit_limit_bytes: physical(status.total_page_file, "ullTotalPageFile"),
            available_commit_bytes: physical(status.avail_page_file, "ullAvailPageFile"),
            reported_slot_count,
            modules,
        };
        data.validate()?;

        let collection = CategoryCollection {
            state: InventoryValueState::Available,
            started_at: started_at.clone(),
            finished_at: now_utc().unwrap_or_else(|| started_at.clone()),
            duration_ms: started.elapsed().as_millis().max(1).min(u64::MAX as u128) as u64,
            data: Some(data),
            issues: Vec::<InventoryIssue>::new(),
            warnings,
        };
        collection.validate()?;
        Ok(collection)
    }

    fn gpu_adapter_kind_from_d3dkmt_flags(flags: u32) -> GpuAdapterKind {
        if flags & ((1 << 2) | (1 << 6) | (1 << 7)) != 0 {
            GpuAdapterKind::Virtual
        } else if flags & (1 << 5) != 0 {
            GpuAdapterKind::Integrated
        } else if flags & (1 << 4) != 0 {
            GpuAdapterKind::Dedicated
        } else {
            GpuAdapterKind::Unknown
        }
    }

    struct GpuAdapterDetails {
        kind: GpuAdapterKind,
        dedicated_memory_bytes: u64,
        shared_memory_bytes: u64,
        is_primary: bool,
        active_outputs: u32,
        graphics_apis: Vec<GraphicsApiInfo>,
        compute_apis: Vec<ComputeApiInfo>,
        video_codecs: Vec<VideoCodecInfo>,
    }

    fn d3d_feature_level_name(level: u32) -> Option<&'static str> {
        match level {
            0xC200 => Some("12_2"),
            0xC100 => Some("12_1"),
            0xC000 => Some("12_0"),
            0xB100 => Some("11_1"),
            0xB000 => Some("11_0"),
            0xA100 => Some("10_1"),
            0xA000 => Some("10_0"),
            0x9300 => Some("9_3"),
            0x9200 => Some("9_2"),
            0x9100 => Some("9_1"),
            _ => None,
        }
    }

    fn query_d3d_capabilities(
        adapter: &::windows::Win32::Graphics::Dxgi::IDXGIAdapter1,
        at: &str,
    ) -> Vec<GraphicsApiInfo> {
        use ::windows::core::Interface;

        type D3d11CreateDevice = unsafe extern "system" fn(
            *mut c_void,
            i32,
            isize,
            u32,
            *const u32,
            u32,
            u32,
            *mut *mut c_void,
            *mut u32,
            *mut *mut c_void,
        ) -> i32;
        type D3d12CreateDevice = unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const ::windows::core::GUID,
            *mut *mut c_void,
        ) -> i32;

        let source = |provider: &str, member: &str| InventorySource {
            provider: provider.into(),
            member: Some(member.into()),
            native_code: None,
        };
        let feature_levels = [
            0xC200, 0xC100, 0xC000, 0xB100, 0xB000, 0xA100, 0xA000, 0x9300, 0x9200, 0x9100,
        ];
        let raw_adapter = adapter.as_raw();

        let d3d11_module = unsafe { LoadLibraryW(wide("d3d11.dll").as_ptr()) };
        let (d3d11_version, d3d11_feature_level) = if d3d11_module == 0 {
            (
                unavailable(at, "O runtime Direct3D 11 não pôde ser carregado."),
                unavailable(at, "Feature level Direct3D 11 indisponível."),
            )
        } else {
            let address =
                unsafe { get_proc_address(d3d11_module, b"D3D11CreateDevice\0".as_ptr()) };
            if address.is_null() {
                (
                    unavailable(at, "D3D11CreateDevice não está exportada pelo runtime."),
                    unavailable(at, "Feature level Direct3D 11 indisponível."),
                )
            } else {
                let create_device: D3d11CreateDevice = unsafe { std::mem::transmute(address) };
                let mut feature_level = 0u32;
                let result = unsafe {
                    create_device(
                        raw_adapter,
                        0, // D3D_DRIVER_TYPE_UNKNOWN: usa exatamente o adaptador DXGI informado.
                        0,
                        0,
                        feature_levels.as_ptr(),
                        feature_levels.len() as u32,
                        7, // D3D11_SDK_VERSION
                        ptr::null_mut(),
                        &mut feature_level,
                        ptr::null_mut(),
                    )
                };
                if result >= 0 {
                    let label = d3d_feature_level_name(feature_level)
                        .unwrap_or("desconhecido")
                        .to_string();
                    (
                        observed(
                            "11".to_string(),
                            "Direct3D 11 / D3D11CreateDevice",
                            "D3D_DRIVER_TYPE_UNKNOWN",
                            at,
                        ),
                        observed(
                            label,
                            "Direct3D 11 / D3D11CreateDevice",
                            "D3D_FEATURE_LEVEL",
                            at,
                        ),
                    )
                } else {
                    let reason = format!(
                        "D3D11CreateDevice recusou este adaptador (HRESULT 0x{:08X}).",
                        result as u32
                    );
                    (
                        unavailable(at, &reason),
                        unavailable(at, "O adaptador não expôs feature level Direct3D 11."),
                    )
                }
            }
        };
        if d3d11_module != 0 {
            unsafe { FreeLibrary(d3d11_module) };
        }

        const IID_ID3D12_DEVICE: ::windows::core::GUID =
            ::windows::core::GUID::from_u128(0x189819f1_1db6_4b57_be54_1821339b85f7);
        let d3d12_module = unsafe { LoadLibraryW(wide("d3d12.dll").as_ptr()) };
        let d3d12 = if d3d12_module == 0 {
            unavailable(at, "O runtime Direct3D 12 não pôde ser carregado.")
        } else {
            let address =
                unsafe { get_proc_address(d3d12_module, b"D3D12CreateDevice\0".as_ptr()) };
            if address.is_null() {
                unavailable(at, "D3D12CreateDevice não está exportada pelo runtime.")
            } else {
                let create_device: D3d12CreateDevice = unsafe { std::mem::transmute(address) };
                feature_levels.iter().copied().find(|level| unsafe {
                    create_device(raw_adapter, *level, &IID_ID3D12_DEVICE, ptr::null_mut()) >= 0
                })
                .and_then(d3d_feature_level_name)
                .map(|label| observed(
                    label.to_string(),
                    "Direct3D 12 / D3D12CreateDevice",
                    "D3D_FEATURE_LEVEL",
                    at,
                ))
                .unwrap_or_else(|| unavailable(
                    at,
                    "D3D12CreateDevice não confirmou suporte neste adaptador a partir do feature level 11_0.",
                ))
            }
        };
        if d3d12_module != 0 {
            unsafe { FreeLibrary(d3d12_module) };
        }

        let d3d12_version = if d3d12.value.is_some() {
            observed(
                "12".to_string(),
                "Direct3D 12 / D3D12CreateDevice",
                "D3D_FEATURE_LEVEL",
                at,
            )
        } else {
            unavailable(
                at,
                d3d12
                    .note
                    .as_deref()
                    .unwrap_or("Direct3D 12 indisponível neste adaptador."),
            )
        };

        vec![
            GraphicsApiInfo {
                api: "direct3d_11".into(),
                version: d3d11_version,
                feature_level: d3d11_feature_level,
                extensions: Vec::new(),
                gl_vendor: None,
                gl_renderer: None,
                glsl_version: None,
            },
            GraphicsApiInfo {
                api: "direct3d_12".into(),
                version: d3d12_version,
                feature_level: d3d12,
                extensions: Vec::new(),
                gl_vendor: None,
                gl_renderer: None,
                glsl_version: None,
            },
        ]
    }

    fn query_video_decode_capabilities(
        adapter: &::windows::Win32::Graphics::Dxgi::IDXGIAdapter1,
        at: &str,
    ) -> Vec<VideoCodecInfo> {
        use ::windows::core::{Interface, GUID};

        type D3d11CreateDevice = unsafe extern "system" fn(
            *mut c_void,
            i32,
            isize,
            u32,
            *const u32,
            u32,
            u32,
            *mut *mut c_void,
            *mut u32,
            *mut *mut c_void,
        ) -> i32;
        type QueryInterface =
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
        type Release = unsafe extern "system" fn(*mut c_void) -> u32;
        type GetProfileCount = unsafe extern "system" fn(*mut c_void) -> u32;
        type GetProfile = unsafe extern "system" fn(*mut c_void, u32, *mut GUID) -> i32;
        type CheckFormat =
            unsafe extern "system" fn(*mut c_void, *const GUID, u32, *mut i32) -> i32;

        let unavailable_codecs = |reason: &str| {
            ["h264", "hevc", "vp9", "av1"]
                .into_iter()
                .map(|codec| VideoCodecInfo {
                    codec: codec.into(),
                    decode_supported: unavailable(at, reason),
                    encode_supported: unavailable(
                        at,
                        "A consulta de codificação por hardware será adicionada em etapa separada.",
                    ),
                    encode_activation_supported: None,
                    encode_input_formats: Vec::new(),
                    encode_output_formats: Vec::new(),
                    encode_format_query_notes: Vec::new(),
                    decode_profiles: Vec::new(),
                })
                .collect::<Vec<_>>()
        };

        let module = unsafe { LoadLibraryW(wide("d3d11.dll").as_ptr()) };
        if module == 0 {
            return unavailable_codecs("O runtime Direct3D 11 não pôde ser carregado.");
        }
        let address = unsafe { get_proc_address(module, b"D3D11CreateDevice\0".as_ptr()) };
        if address.is_null() {
            unsafe { FreeLibrary(module) };
            return unavailable_codecs("D3D11CreateDevice não está exportada pelo runtime.");
        }

        let create_device: D3d11CreateDevice = unsafe { std::mem::transmute(address) };
        let feature_levels = [0xC200, 0xC100, 0xC000, 0xB100, 0xB000, 0xA100, 0xA000];
        let mut device = ptr::null_mut();
        let mut selected_level = 0u32;
        let result = unsafe {
            create_device(
                adapter.as_raw(),
                0,
                0,
                0,
                feature_levels.as_ptr(),
                feature_levels.len() as u32,
                7,
                &mut device,
                &mut selected_level,
                ptr::null_mut(),
            )
        };
        if result < 0 || device.is_null() {
            unsafe { FreeLibrary(module) };
            return unavailable_codecs(&format!(
                "Não foi possível criar dispositivo D3D11 para consultar vídeo (HRESULT 0x{:08X}).",
                result as u32
            ));
        }

        const IID_ID3D11_VIDEO_DEVICE: GUID =
            GUID::from_u128(0x10ec4d5b_975a_4689_b9e4_d0aac30fe333);
        let unknown_vtable = unsafe { *(device as *mut *mut *mut c_void) };
        let query_interface: QueryInterface = unsafe { std::mem::transmute(*unknown_vtable) };
        let release_device: Release = unsafe { std::mem::transmute(*unknown_vtable.add(2)) };
        let mut video_device = ptr::null_mut();
        let query_result =
            unsafe { query_interface(device, &IID_ID3D11_VIDEO_DEVICE, &mut video_device) };
        if query_result < 0 || video_device.is_null() {
            unsafe {
                release_device(device);
                FreeLibrary(module);
            }
            return unavailable_codecs("O driver não expôs ID3D11VideoDevice para este adaptador.");
        }

        let video_vtable = unsafe { *(video_device as *mut *mut *mut c_void) };
        // ID3D11VideoDevice: slots 11/12/13 após os três métodos IUnknown.
        let get_profile_count: GetProfileCount =
            unsafe { std::mem::transmute(*video_vtable.add(11)) };
        let get_profile: GetProfile = unsafe { std::mem::transmute(*video_vtable.add(12)) };
        let check_format: CheckFormat = unsafe { std::mem::transmute(*video_vtable.add(13)) };
        let release_video: Release = unsafe { std::mem::transmute(*video_vtable.add(2)) };

        let profile_count = unsafe { get_profile_count(video_device) }.min(4096);
        let mut profiles = Vec::with_capacity(profile_count as usize);
        for index in 0..profile_count {
            let mut profile = GUID::zeroed();
            if unsafe { get_profile(video_device, index, &mut profile) } >= 0 {
                profiles.push(profile);
            }
        }

        let codec_profiles: [(&str, &[GUID], &[u32]); 4] = [
            (
                "h264",
                &[GUID::from_u128(0x1b81be68_a0c7_11d3_b984_00c04f2e73c5)],
                &[103],
            ),
            (
                "hevc",
                &[
                    GUID::from_u128(0x5b11d51b_2f4c_4452_bcc3_09f2a1160cc0),
                    GUID::from_u128(0x107af0e0_ef1a_4d19_aba8_67a163073d13),
                ],
                &[103, 104],
            ),
            (
                "vp9",
                &[
                    GUID::from_u128(0x463707f8_a1d0_4585_876d_83aa6d60b89e),
                    GUID::from_u128(0xa4c749ef_6ecf_48aa_8448_50a7a1165ff7),
                ],
                &[103, 104],
            ),
            (
                "av1",
                &[GUID::from_u128(0xb8be4ccb_cf53_46ba_8d59_d6b8a6da5d2a)],
                &[103, 104],
            ),
        ];

        let mut codecs = Vec::with_capacity(codec_profiles.len());
        for (codec, known_profiles, formats) in codec_profiles {
            let mut matched_profiles = Vec::new();
            for known in known_profiles {
                if profiles.iter().any(|profile| profile == known) {
                    let mut format_supported = false;
                    for format in formats {
                        let mut supported = 0i32;
                        if unsafe { check_format(video_device, known, *format, &mut supported) }
                            >= 0
                            && supported != 0
                        {
                            format_supported = true;
                            break;
                        }
                    }
                    if format_supported {
                        matched_profiles.push(format!("{known:?}"));
                    }
                }
            }
            let decode_supported = observed(
                !matched_profiles.is_empty(),
                "Direct3D 11 Video / ID3D11VideoDevice",
                "GetVideoDecoderProfile + CheckVideoDecoderFormat",
                at,
            );
            codecs.push(VideoCodecInfo {
                codec: codec.into(),
                decode_supported,
                encode_supported: unavailable(
                    at,
                    "Codificação por hardware ainda não consultada; será identificada via Media Foundation.",
                ),
                encode_activation_supported: None,
                encode_input_formats: Vec::new(),
                encode_output_formats: Vec::new(),
                encode_format_query_notes: Vec::new(),
                decode_profiles: matched_profiles,
            });
        }

        unsafe {
            release_video(video_device);
            release_device(device);
            FreeLibrary(module);
        }
        codecs
    }

    struct VideoEncodeCapability {
        codec: String,
        enumerated: Observed<bool>,
        activated: Observed<bool>,
        input_formats: Vec<String>,
        output_formats: Vec<String>,
        format_query_notes: Vec<String>,
    }

    fn query_video_encode_capabilities(
        adapter: &::windows::Win32::Graphics::Dxgi::IDXGIAdapter1,
        at: &str,
    ) -> Vec<VideoEncodeCapability> {
        use ::windows::core::GUID;
        use ::windows::Win32::System::Com::CoTaskMemFree;

        type MfStartup = unsafe extern "system" fn(u32, u32) -> i32;
        type MfShutdown = unsafe extern "system" fn() -> i32;
        type MfCreateAttributes = unsafe extern "system" fn(*mut *mut c_void, u32) -> i32;
        type MftEnum2 = unsafe extern "system" fn(
            GUID,
            u32,
            *const MftRegisterTypeInfo,
            *const MftRegisterTypeInfo,
            *mut c_void,
            *mut *mut *mut c_void,
            *mut u32,
        ) -> i32;
        type SetBlob = unsafe extern "system" fn(*mut c_void, *const GUID, *const u8, u32) -> i32;
        type Release = unsafe extern "system" fn(*mut c_void) -> u32;
        type ActivateObject =
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
        type GetAvailableType =
            unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32;
        type SetInputType = unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> i32;
        type SetOutputType = unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> i32;
        type GetTransformAttributes =
            unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
        type GetUint32 = unsafe extern "system" fn(*mut c_void, *const GUID, *mut u32) -> i32;
        type SetUint32 = unsafe extern "system" fn(*mut c_void, *const GUID, u32) -> i32;
        type SetUint64 = unsafe extern "system" fn(*mut c_void, *const GUID, u64) -> i32;
        type SetGuid = unsafe extern "system" fn(*mut c_void, *const GUID, *const GUID) -> i32;
        type GetGuid = unsafe extern "system" fn(*mut c_void, *const GUID, *mut GUID) -> i32;

        #[repr(C)]
        struct MftRegisterTypeInfo {
            major_type: GUID,
            subtype: GUID,
        }

        let unavailable_codecs = |reason: &str| {
            ["h264", "hevc", "vp9", "av1"]
                .into_iter()
                .map(|codec| VideoEncodeCapability {
                    codec: codec.to_string(),
                    enumerated: unavailable(at, reason),
                    activated: unavailable(
                        at,
                        "O encoder não pôde ser ativado porque a enumeração falhou.",
                    ),
                    input_formats: Vec::new(),
                    output_formats: Vec::new(),
                    format_query_notes: Vec::new(),
                })
                .collect::<Vec<_>>()
        };

        let module = unsafe { LoadLibraryW(wide("mfplat.dll").as_ptr()) };
        if module == 0 {
            return unavailable_codecs("Media Foundation (mfplat.dll) não pôde ser carregado.");
        }

        let startup_address = unsafe { get_proc_address(module, b"MFStartup\0".as_ptr()) };
        let shutdown_address = unsafe { get_proc_address(module, b"MFShutdown\0".as_ptr()) };
        let create_address = unsafe { get_proc_address(module, b"MFCreateAttributes\0".as_ptr()) };
        let enum_address = unsafe { get_proc_address(module, b"MFTEnum2\0".as_ptr()) };
        if startup_address.is_null()
            || shutdown_address.is_null()
            || create_address.is_null()
            || enum_address.is_null()
        {
            unsafe { FreeLibrary(module) };
            return unavailable_codecs("A versão do Media Foundation não expõe as funções necessárias para enumerar encoders.");
        }

        let startup: MfStartup = unsafe { std::mem::transmute(startup_address) };
        let shutdown: MfShutdown = unsafe { std::mem::transmute(shutdown_address) };
        let create_attributes: MfCreateAttributes = unsafe { std::mem::transmute(create_address) };
        let enum_mfts: MftEnum2 = unsafe { std::mem::transmute(enum_address) };
        let startup_result = unsafe { startup(0x0002_0070, 0) };
        if startup_result < 0 {
            unsafe { FreeLibrary(module) };
            return unavailable_codecs(&format!(
                "MFStartup falhou (HRESULT 0x{:08X}).",
                startup_result as u32
            ));
        }

        const MFT_ENUM_ADAPTER_LUID: GUID = GUID::from_u128(0x1d39518c_e220_4da8_a07f_ba172552d6b1);
        const MFT_CATEGORY_VIDEO_ENCODER: GUID =
            GUID::from_u128(0xf79eac7d_e545_4387_bdee_d647d7bde42a);
        const MF_MEDIA_TYPE_VIDEO: GUID = GUID::from_u128(0x73646976_0000_0010_8000_00aa00389b71);
        const MF_MT_SUBTYPE: GUID = GUID::from_u128(0xf7e34c9a_42e8_4714_b74b_cb29d72c35e5);
        const MF_MT_MAJOR_TYPE: GUID = GUID::from_u128(0x48eba18e_f8c9_4687_bf11_0a74c9f96a8f);
        const MF_MT_AVG_BITRATE: GUID = GUID::from_u128(0x20332624_fb0d_4d9e_bd0d_cbf6786c102e);
        const MF_MT_FRAME_SIZE: GUID = GUID::from_u128(0x1652c33d_d6b2_4012_b834_72030849a37d);
        const MF_MT_FRAME_RATE: GUID = GUID::from_u128(0xc459a2e8_3d2c_4e44_b132_fee5156c7bb0);
        const MF_MT_INTERLACE_MODE: GUID = GUID::from_u128(0xe2724bb8_e676_4806_b4b2_a8d6efb44ccd);
        const MF_MT_PIXEL_ASPECT_RATIO: GUID =
            GUID::from_u128(0xc6376a1e_8d0a_4027_be45_6d9a0ad39bb6);
        const MF_MT_MPEG2_PROFILE: GUID = GUID::from_u128(0xad76a80b_2d5c_4e0b_b375_64e520137036);
        const MF_TRANSFORM_ASYNC: GUID = GUID::from_u128(0xf81a699a_649a_497d_8c73_29f8fed6ad7a);
        const MF_TRANSFORM_ASYNC_UNLOCK: GUID =
            GUID::from_u128(0xe5666d6b_3422_4eb6_a421_da7db1f8e207);
        const IID_IMF_TRANSFORM: GUID = GUID::from_u128(0xbf94c121_5b05_4e6f_8000_ba598961414d);

        let adapter_desc = match unsafe { adapter.GetDesc1() } {
            Ok(desc) => desc,
            Err(error) => {
                unsafe {
                    shutdown();
                    FreeLibrary(module);
                }
                return unavailable_codecs(&format!("Não foi possível obter o LUID DXGI: {error}"));
            }
        };
        let luid = adapter_desc.AdapterLuid;
        let luid_bytes = [luid.LowPart.to_le_bytes(), luid.HighPart.to_le_bytes()].concat();
        let mut attributes = ptr::null_mut();
        let create_result = unsafe { create_attributes(&mut attributes, 1) };
        if create_result < 0 || attributes.is_null() {
            unsafe {
                shutdown();
                FreeLibrary(module);
            }
            return unavailable_codecs(&format!(
                "MFCreateAttributes falhou (HRESULT 0x{:08X}).",
                create_result as u32
            ));
        }

        let attr_vtable = unsafe { *(attributes as *mut *mut *mut c_void) };
        let set_blob: SetBlob = unsafe { std::mem::transmute(*attr_vtable.add(26)) };
        let release_attributes: Release = unsafe { std::mem::transmute(*attr_vtable.add(2)) };
        let set_result =
            unsafe { set_blob(attributes, &MFT_ENUM_ADAPTER_LUID, luid_bytes.as_ptr(), 8) };
        if set_result < 0 {
            unsafe {
                release_attributes(attributes);
                shutdown();
                FreeLibrary(module);
            }
            return unavailable_codecs(&format!(
                "Não foi possível filtrar pelo LUID (HRESULT 0x{:08X}).",
                set_result as u32
            ));
        }

        let codecs = [
            (
                "h264",
                GUID::from_u128(0x34363248_0000_0010_8000_00aa00389b71),
            ),
            (
                "hevc",
                GUID::from_u128(0x43564548_0000_0010_8000_00aa00389b71),
            ),
            (
                "vp9",
                GUID::from_u128(0x30395056_0000_0010_8000_00aa00389b71),
            ),
            (
                "av1",
                GUID::from_u128(0x31305641_0000_0010_8000_00aa00389b71),
            ),
        ];
        let known_formats = [
            (
                GUID::from_u128(0x3231564e_0000_0010_8000_00aa00389b71),
                "NV12",
            ),
            (
                GUID::from_u128(0x30313050_0000_0010_8000_00aa00389b71),
                "P010",
            ),
            (
                GUID::from_u128(0x32595559_0000_0010_8000_00aa00389b71),
                "YUY2",
            ),
            (
                GUID::from_u128(0x00000016_0000_0010_8000_00aa00389b71),
                "RGB32",
            ),
            (
                GUID::from_u128(0x34363248_0000_0010_8000_00aa00389b71),
                "H.264",
            ),
            (
                GUID::from_u128(0x43564548_0000_0010_8000_00aa00389b71),
                "HEVC",
            ),
            (
                GUID::from_u128(0x30395056_0000_0010_8000_00aa00389b71),
                "VP9",
            ),
            (
                GUID::from_u128(0x31305641_0000_0010_8000_00aa00389b71),
                "AV1",
            ),
        ];
        let mut results = Vec::with_capacity(codecs.len());
        for (codec, subtype) in codecs {
            let output_type = MftRegisterTypeInfo {
                major_type: MF_MEDIA_TYPE_VIDEO,
                subtype,
            };
            let mut activations: *mut *mut c_void = ptr::null_mut();
            let mut count = 0u32;
            let enum_result = unsafe {
                enum_mfts(
                    MFT_CATEGORY_VIDEO_ENCODER,
                    0x04 | 0x40,
                    ptr::null(),
                    &output_type,
                    attributes,
                    &mut activations,
                    &mut count,
                )
            };
            if enum_result < 0 {
                results.push(VideoEncodeCapability {
                    codec: codec.into(),
                    enumerated: unavailable(
                        at,
                        &format!("MFTEnum2 falhou (HRESULT 0x{:08X}).", enum_result as u32),
                    ),
                    activated: unavailable(
                        at,
                        "A ativação não foi consultada porque a enumeração falhou.",
                    ),
                    input_formats: Vec::new(),
                    output_formats: Vec::new(),
                    format_query_notes: Vec::new(),
                });
                continue;
            }

            let enumerated = observed(
                count > 0,
                "Media Foundation / MFTEnum2",
                "MFT_CATEGORY_VIDEO_ENCODER + HARDWARE + MFT_ENUM_ADAPTER_LUID",
                at,
            );
            let mut activation_succeeded = false;
            let mut activation_attempted = false;
            let mut input_formats = Vec::new();
            let mut output_formats = Vec::new();
            let mut format_query_notes = Vec::new();

            if !activations.is_null() {
                for index in 0..count.min(32) {
                    let activation = unsafe { *activations.add(index as usize) };
                    if activation.is_null() {
                        continue;
                    }
                    let activation_vtable = unsafe { *(activation as *mut *mut *mut c_void) };
                    // IMFActivate herda IMFAttributes (33 slots); ActivateObject vem em seguida.
                    let activate: ActivateObject =
                        unsafe { std::mem::transmute(*activation_vtable.add(33)) };
                    let mut transform = ptr::null_mut();
                    activation_attempted = true;
                    let hr = unsafe { activate(activation, &IID_IMF_TRANSFORM, &mut transform) };
                    if hr >= 0 && !transform.is_null() {
                        activation_succeeded = true;
                        let transform_vtable = unsafe { *(transform as *mut *mut *mut c_void) };
                        let get_transform_attributes: GetTransformAttributes =
                            unsafe { std::mem::transmute(*transform_vtable.add(8)) };
                        let get_input: GetAvailableType =
                            unsafe { std::mem::transmute(*transform_vtable.add(13)) };
                        let get_output: GetAvailableType =
                            unsafe { std::mem::transmute(*transform_vtable.add(14)) };
                        let set_input: SetInputType =
                            unsafe { std::mem::transmute(*transform_vtable.add(15)) };
                        let set_output: SetOutputType =
                            unsafe { std::mem::transmute(*transform_vtable.add(16)) };
                        let release_transform: Release =
                            unsafe { std::mem::transmute(*transform_vtable.add(2)) };

                        // IMFTransform::GetAttributes (slot 8) retorna a loja de atributos
                        // do MFT. MFTs assíncronos precisam ser desbloqueados antes do uso
                        // fora do pipeline Media Foundation.
                        let mut transform_attributes = ptr::null_mut();
                        let attributes_result = unsafe {
                            get_transform_attributes(transform, &mut transform_attributes)
                        };
                        let mut async_unlocked = true;
                        if attributes_result >= 0 && !transform_attributes.is_null() {
                            let attributes_vtable =
                                unsafe { *(transform_attributes as *mut *mut *mut c_void) };
                            let get_uint32: GetUint32 =
                                unsafe { std::mem::transmute(*attributes_vtable.add(7)) };
                            let set_uint32: SetUint32 =
                                unsafe { std::mem::transmute(*attributes_vtable.add(21)) };
                            let release_transform_attributes: Release =
                                unsafe { std::mem::transmute(*attributes_vtable.add(2)) };
                            let mut is_async = 0u32;
                            let async_result = unsafe {
                                get_uint32(transform_attributes, &MF_TRANSFORM_ASYNC, &mut is_async)
                            };
                            if async_result >= 0 && is_async != 0 {
                                let unlock_result = unsafe {
                                    set_uint32(transform_attributes, &MF_TRANSFORM_ASYNC_UNLOCK, 1)
                                };
                                if unlock_result < 0 {
                                    async_unlocked = false;
                                    format_query_notes.push(format!(
                                        "MF_TRANSFORM_ASYNC_UNLOCK falhou: HRESULT 0x{:08X}.",
                                        unlock_result as u32
                                    ));
                                }
                            }
                            unsafe { release_transform_attributes(transform_attributes) };
                        } else if attributes_result < 0 {
                            async_unlocked = false;
                            format_query_notes.push(format!(
                                "IMFTransform::GetAttributes falhou: HRESULT 0x{:08X}.",
                                attributes_result as u32
                            ));
                        }

                        // Encoders Media Foundation exigem a negociação na ordem
                        // saída -> entrada. MF_E_TRANSFORM_TYPE_NOT_SET em
                        // GetInputAvailableType significa que ainda falta configurar
                        // um tipo de saída válido.
                        if async_unlocked {
                            let mut output_type_configured = false;
                            for output_index in 0..32u32 {
                                let mut output_type = ptr::null_mut();
                                let output_result = unsafe {
                                    get_output(transform, 0, output_index, &mut output_type)
                                };
                                if output_result < 0 || output_type.is_null() {
                                    if output_result != 0xC00D36B9u32 as i32 {
                                        format_query_notes.push(format!(
                                            "GetOutputAvailableType[0,{output_index}] antes da entrada falhou: HRESULT 0x{:08X}.",
                                            output_result as u32
                                        ));
                                    }
                                    break;
                                }

                                let output_vtable =
                                    unsafe { *(output_type as *mut *mut *mut c_void) };
                                let get_output_guid: GetGuid =
                                    unsafe { std::mem::transmute(*output_vtable.add(10)) };
                                let release_output: Release =
                                    unsafe { std::mem::transmute(*output_vtable.add(2)) };
                                let mut output_subtype = GUID::zeroed();
                                let subtype_known = unsafe {
                                    get_output_guid(
                                        output_type,
                                        &MF_MT_SUBTYPE,
                                        &mut output_subtype,
                                    )
                                } >= 0;
                                let output_label = if subtype_known {
                                    known_formats
                                        .iter()
                                        .find(|(guid, _)| *guid == output_subtype)
                                        .map(|(_, label)| (*label).to_string())
                                } else {
                                    None
                                };

                                // Aplica o tipo no MFT de sondagem para liberar a
                                // enumeração dos formatos de entrada do encoder.
                                let mut set_result =
                                    unsafe { set_output(transform, 0, output_type, 0) };
                                if set_result < 0 {
                                    // Alguns MFTs de hardware retornam apenas o subtipo
                                    // em GetOutputAvailableType e exigem os atributos
                                    // obrigatórios do fluxo codificado antes de aceitá-lo.
                                    let media_attributes_vtable =
                                        unsafe { *(output_type as *mut *mut *mut c_void) };
                                    let set_media_guid: SetGuid = unsafe {
                                        std::mem::transmute(*media_attributes_vtable.add(24))
                                    };
                                    let set_media_uint32: SetUint32 = unsafe {
                                        std::mem::transmute(*media_attributes_vtable.add(21))
                                    };
                                    let set_media_uint64: SetUint64 = unsafe {
                                        std::mem::transmute(*media_attributes_vtable.add(22))
                                    };
                                    let frame_size = (1920u64 << 32) | 1080u64;
                                    let frame_rate = (30u64 << 32) | 1u64;
                                    let pixel_aspect = (1u64 << 32) | 1u64;
                                    let profile = if codec == "h264" { 77 } else { 1 };
                                    let attribute_results = [
                                        unsafe {
                                            set_media_guid(
                                                output_type,
                                                &MF_MT_MAJOR_TYPE,
                                                &MF_MEDIA_TYPE_VIDEO,
                                            )
                                        },
                                        unsafe {
                                            set_media_uint32(
                                                output_type,
                                                &MF_MT_AVG_BITRATE,
                                                8_000_000,
                                            )
                                        },
                                        unsafe {
                                            set_media_uint64(
                                                output_type,
                                                &MF_MT_FRAME_SIZE,
                                                frame_size,
                                            )
                                        },
                                        unsafe {
                                            set_media_uint64(
                                                output_type,
                                                &MF_MT_FRAME_RATE,
                                                frame_rate,
                                            )
                                        },
                                        unsafe {
                                            set_media_uint32(output_type, &MF_MT_INTERLACE_MODE, 2)
                                        },
                                        unsafe {
                                            set_media_uint32(
                                                output_type,
                                                &MF_MT_MPEG2_PROFILE,
                                                profile,
                                            )
                                        },
                                        unsafe {
                                            set_media_uint64(
                                                output_type,
                                                &MF_MT_PIXEL_ASPECT_RATIO,
                                                pixel_aspect,
                                            )
                                        },
                                    ];
                                    if let Some(attribute_error) =
                                        attribute_results.iter().find(|result| **result < 0)
                                    {
                                        format_query_notes.push(format!(
                                            "Configuração dos atributos do tipo de saída falhou: HRESULT 0x{:08X}.",
                                            *attribute_error as u32
                                        ));
                                    } else {
                                        set_result =
                                            unsafe { set_output(transform, 0, output_type, 0) };
                                        if set_result >= 0 {
                                            format_query_notes.push(
                                                "Tipo de saída aceito após configurar atributos de vídeo (1920x1080, 30 fps, perfil Main)."
                                                    .into(),
                                            );
                                        }
                                    }
                                }
                                unsafe { release_output(output_type) };
                                if set_result < 0 {
                                    format_query_notes.push(format!(
                                        "SetOutputType para saída {output_index} falhou mesmo após configurar atributos: HRESULT 0x{:08X}.",
                                        set_result as u32
                                    ));
                                    continue;
                                }

                                output_type_configured = true;
                                if let Some(label) = output_label {
                                    if !output_formats.iter().any(|value| value == &label) {
                                        output_formats.push(label);
                                    }
                                }

                                for input_index in 0..32u32 {
                                    let mut media_type = ptr::null_mut();
                                    let type_result = unsafe {
                                        get_input(transform, 0, input_index, &mut media_type)
                                    };
                                    if type_result < 0 || media_type.is_null() {
                                        if type_result != 0xC00D36B9u32 as i32 {
                                            format_query_notes.push(format!(
                                                "GetInputAvailableType[0,{input_index}] após definir saída {output_index} falhou: HRESULT 0x{:08X}.",
                                                type_result as u32
                                            ));
                                        }
                                        break;
                                    }

                                    let media_vtable =
                                        unsafe { *(media_type as *mut *mut *mut c_void) };
                                    let get_guid: GetGuid =
                                        unsafe { std::mem::transmute(*media_vtable.add(10)) };
                                    let release_media: Release =
                                        unsafe { std::mem::transmute(*media_vtable.add(2)) };
                                    let mut media_subtype = GUID::zeroed();
                                    if unsafe {
                                        get_guid(media_type, &MF_MT_SUBTYPE, &mut media_subtype)
                                    } >= 0
                                    {
                                        if let Some((_, label)) = known_formats
                                            .iter()
                                            .find(|(guid, _)| *guid == media_subtype)
                                        {
                                            if !input_formats.iter().any(|value| value == label) {
                                                input_formats.push((*label).to_string());
                                            }
                                        }
                                    }

                                    // TEST_ONLY valida compatibilidade sem substituir
                                    // o estado de entrada do MFT.
                                    let input_result =
                                        unsafe { set_input(transform, 0, media_type, 1) };
                                    unsafe { release_media(media_type) };
                                    if input_result < 0 {
                                        format_query_notes.push(format!(
                                            "SetInputType(TEST_ONLY) para entrada {input_index} após saída {output_index} falhou: HRESULT 0x{:08X}.",
                                            input_result as u32
                                        ));
                                    }
                                }
                                // Um encoder pode expor vários tipos de saída. Cada
                                // tipo precisa ser aplicado antes de consultar entradas;
                                // a próxima iteração negocia outro tipo no mesmo MFT.
                            }
                            // Alguns encoders (incluindo o MFT NVIDIA) exigem a
                            // ordem inversa: primeiro um tipo de entrada concreto e,
                            // depois, um tipo de saída. Só tentamos esse caminho quando
                            // nenhuma saída foi aceita no fluxo saída -> entrada acima;
                            // assim preservamos o caminho já validado na Vega 7.
                            if !output_type_configured {
                                format_query_notes.push(
                                    "A negociação saída -> entrada não foi aceita; tentando entrada -> saída."
                                        .into(),
                                );
                                for input_index in 0..32u32 {
                                    let mut input_type = ptr::null_mut();
                                    let input_result = unsafe {
                                        get_input(transform, 0, input_index, &mut input_type)
                                    };
                                    if input_result < 0 || input_type.is_null() {
                                        if input_result != 0xC00D36B9u32 as i32 {
                                            format_query_notes.push(format!(
                                                "GetInputAvailableType[0,{input_index}] na tentativa entrada -> saída falhou: HRESULT 0x{:08X}.",
                                                input_result as u32
                                            ));
                                        }
                                        break;
                                    }

                                    let input_vtable =
                                        unsafe { *(input_type as *mut *mut *mut c_void) };
                                    let get_input_guid: GetGuid =
                                        unsafe { std::mem::transmute(*input_vtable.add(10)) };
                                    let release_input: Release =
                                        unsafe { std::mem::transmute(*input_vtable.add(2)) };
                                    let mut input_subtype = GUID::zeroed();
                                    let input_label = if unsafe {
                                        get_input_guid(
                                            input_type,
                                            &MF_MT_SUBTYPE,
                                            &mut input_subtype,
                                        )
                                    } >= 0
                                    {
                                        known_formats
                                            .iter()
                                            .find(|(guid, _)| *guid == input_subtype)
                                            .map(|(_, label)| (*label).to_string())
                                    } else {
                                        None
                                    };

                                    let set_input_result =
                                        unsafe { set_input(transform, 0, input_type, 0) };
                                    unsafe { release_input(input_type) };
                                    if set_input_result < 0 {
                                        format_query_notes.push(format!(
                                            "SetInputType para entrada {input_index} na tentativa entrada -> saída falhou: HRESULT 0x{:08X}.",
                                            set_input_result as u32
                                        ));
                                        continue;
                                    }
                                    if let Some(label) = input_label {
                                        if !input_formats.iter().any(|value| value == &label) {
                                            input_formats.push(label);
                                        }
                                    }

                                    let mut output_accepted_for_input = false;
                                    for output_index in 0..32u32 {
                                        let mut candidate_output = ptr::null_mut();
                                        let candidate_result = unsafe {
                                            get_output(
                                                transform,
                                                0,
                                                output_index,
                                                &mut candidate_output,
                                            )
                                        };
                                        if candidate_result < 0 || candidate_output.is_null() {
                                            if candidate_result != 0xC00D36B9u32 as i32 {
                                                format_query_notes.push(format!(
                                                    "GetOutputAvailableType[0,{output_index}] após entrada {input_index} falhou: HRESULT 0x{:08X}.",
                                                    candidate_result as u32
                                                ));
                                            }
                                            break;
                                        }

                                        let output_vtable =
                                            unsafe { *(candidate_output as *mut *mut *mut c_void) };
                                        let get_output_guid: GetGuid =
                                            unsafe { std::mem::transmute(*output_vtable.add(10)) };
                                        let release_output: Release =
                                            unsafe { std::mem::transmute(*output_vtable.add(2)) };
                                        let mut output_subtype = GUID::zeroed();
                                        let output_label = if unsafe {
                                            get_output_guid(
                                                candidate_output,
                                                &MF_MT_SUBTYPE,
                                                &mut output_subtype,
                                            )
                                        } >= 0
                                        {
                                            known_formats
                                                .iter()
                                                .find(|(guid, _)| *guid == output_subtype)
                                                .map(|(_, label)| (*label).to_string())
                                        } else {
                                            None
                                        };

                                        let set_output_result = unsafe {
                                            set_output(transform, 0, candidate_output, 0)
                                        };
                                        unsafe { release_output(candidate_output) };
                                        if set_output_result < 0 {
                                            format_query_notes.push(format!(
                                                "SetOutputType para saída {output_index} após entrada {input_index} falhou: HRESULT 0x{:08X}.",
                                                set_output_result as u32
                                            ));
                                            continue;
                                        }

                                        output_accepted_for_input = true;
                                        output_type_configured = true;
                                        if let Some(label) = output_label {
                                            if !output_formats.iter().any(|value| value == &label) {
                                                output_formats.push(label);
                                            }
                                        }
                                    }
                                    if output_accepted_for_input {
                                        // O MFT pode expor mais de uma saída para a
                                        // mesma entrada; seguimos enumerando-as.
                                    }
                                }
                                if !output_type_configured {
                                    format_query_notes.push(
                                        "Nenhum tipo de saída foi aceito também na tentativa entrada -> saída."
                                            .into(),
                                    );
                                }
                            }
                        } else {
                            format_query_notes.push(
                                "Consulta de formatos ignorada porque o MFT assíncrono não pôde ser desbloqueado."
                                    .into(),
                            );
                        }
                        unsafe {
                            release_transform(transform);
                        }
                    }
                    let release_activation: Release =
                        unsafe { std::mem::transmute(*activation_vtable.add(2)) };
                    unsafe {
                        release_activation(activation);
                    }
                }
                unsafe {
                    CoTaskMemFree(Some(activations.cast()));
                }
            }

            let activated = if !enumerated.value.unwrap_or(false) {
                observed(
                    false,
                    "Media Foundation / IMFActivate",
                    "IMFActivate::ActivateObject(IMFTransform)",
                    at,
                )
            } else if activation_succeeded {
                observed(
                    true,
                    "Media Foundation / IMFActivate",
                    "IMFActivate::ActivateObject(IMFTransform)",
                    at,
                )
            } else if activation_attempted {
                observed(
                    false,
                    "Media Foundation / IMFActivate",
                    "IMFActivate::ActivateObject(IMFTransform)",
                    at,
                )
            } else {
                unavailable(
                    at,
                    "MFTEnum2 encontrou encoder, mas não retornou objeto IMFActivate utilizável.",
                )
            };
            results.push(VideoEncodeCapability {
                codec: codec.into(),
                enumerated,
                activated,
                input_formats,
                output_formats,
                format_query_notes,
            });
        }

        unsafe {
            release_attributes(attributes);
            shutdown();
            FreeLibrary(module);
        }
        results
    }

    fn dxgi_luid_bytes(low_part: u32, high_part: i32) -> [u8; 8] {
        let mut bytes = [0u8; 8];
        bytes[..4].copy_from_slice(&low_part.to_le_bytes());
        bytes[4..].copy_from_slice(&high_part.to_le_bytes());
        bytes
    }

    fn vulkan_api_version(version: u32) -> String {
        let major = version >> 22;
        let minor = (version >> 12) & 0x3ff;
        let patch = version & 0xfff;
        format!("{major}.{minor}.{patch}")
    }

    fn query_vulkan_capabilities(expected_luid: [u8; 8], at: &str) -> GraphicsApiInfo {
        #[repr(C)]
        struct VkApplicationInfo {
            s_type: i32,
            p_next: *const c_void,
            application_name: *const i8,
            application_version: u32,
            engine_name: *const i8,
            engine_version: u32,
            api_version: u32,
        }

        #[repr(C)]
        struct VkInstanceCreateInfo {
            s_type: i32,
            p_next: *const c_void,
            flags: u32,
            application_info: *const VkApplicationInfo,
            enabled_layer_count: u32,
            enabled_layer_names: *const *const i8,
            enabled_extension_count: u32,
            enabled_extension_names: *const *const i8,
        }

        #[repr(C)]
        struct VkPhysicalDeviceIdProperties {
            s_type: i32,
            p_next: *mut c_void,
            device_uuid: [u8; 16],
            driver_uuid: [u8; 16],
            device_luid: [u8; 8],
            device_node_mask: u32,
            device_luid_valid: u32,
        }

        #[repr(C)]
        struct VkPhysicalDeviceProperties2 {
            s_type: i32,
            p_next: *mut c_void,
            // VkPhysicalDeviceProperties is larger than 824 bytes on supported
            // Windows targets. Keep an aligned opaque buffer; apiVersion is its
            // first u32 member, as specified by Vulkan.
            properties: [u64; 128],
        }

        type VkGetInstanceProcAddr =
            unsafe extern "system" fn(*mut c_void, *const i8) -> *mut c_void;
        type VkCreateInstance = unsafe extern "system" fn(
            *const VkInstanceCreateInfo,
            *const c_void,
            *mut *mut c_void,
        ) -> i32;
        type VkDestroyInstance = unsafe extern "system" fn(*mut c_void, *const c_void);
        type VkEnumeratePhysicalDevices =
            unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut c_void) -> i32;
        type VkGetPhysicalDeviceProperties2 =
            unsafe extern "system" fn(*mut c_void, *mut VkPhysicalDeviceProperties2);

        let unavailable_api = |reason: &str| GraphicsApiInfo {
            api: "vulkan".into(),
            version: unavailable(at, reason),
            feature_level: not_applicable(at, "Vulkan não utiliza feature level Direct3D."),
            extensions: Vec::new(),
            gl_vendor: None,
            gl_renderer: None,
            glsl_version: None,
        };

        let module = unsafe { LoadLibraryW(wide("vulkan-1.dll").as_ptr()) };
        if module == 0 {
            return unavailable_api("O loader Vulkan (vulkan-1.dll) não está disponível.");
        }

        let result = (|| -> Result<String, String> {
            let get_instance_proc_addr =
                unsafe { get_proc_address(module, b"vkGetInstanceProcAddr\0".as_ptr()) };
            if get_instance_proc_addr.is_null() {
                return Err("vkGetInstanceProcAddr não está exportada pelo loader Vulkan.".into());
            }
            let get_proc_addr: VkGetInstanceProcAddr =
                unsafe { std::mem::transmute(get_instance_proc_addr) };
            let create_instance_ptr =
                unsafe { get_proc_addr(ptr::null_mut(), b"vkCreateInstance\0".as_ptr().cast()) };
            if create_instance_ptr.is_null() {
                return Err("vkCreateInstance não está disponível.".into());
            }
            let create_instance: VkCreateInstance =
                unsafe { std::mem::transmute(create_instance_ptr) };

            let app_name = b"QBoa Digital\0";
            let app_info = VkApplicationInfo {
                s_type: 0,
                p_next: ptr::null(),
                application_name: app_name.as_ptr().cast(),
                application_version: 1,
                engine_name: app_name.as_ptr().cast(),
                engine_version: 1,
                api_version: (1 << 22) | (1 << 12), // Vulkan 1.1
            };
            let create_info = VkInstanceCreateInfo {
                s_type: 1,
                p_next: ptr::null(),
                flags: 0,
                application_info: &app_info,
                enabled_layer_count: 0,
                enabled_layer_names: ptr::null(),
                enabled_extension_count: 0,
                enabled_extension_names: ptr::null(),
            };
            let mut instance = ptr::null_mut();
            let status = unsafe { create_instance(&create_info, ptr::null(), &mut instance) };
            if status != 0 || instance.is_null() {
                return Err(format!("vkCreateInstance falhou (VkResult {status})."));
            }

            let destroy_ptr =
                unsafe { get_proc_addr(instance, b"vkDestroyInstance\0".as_ptr().cast()) };
            let enumerate_ptr =
                unsafe { get_proc_addr(instance, b"vkEnumeratePhysicalDevices\0".as_ptr().cast()) };
            let properties2_ptr = unsafe {
                get_proc_addr(
                    instance,
                    b"vkGetPhysicalDeviceProperties2\0".as_ptr().cast(),
                )
            };
            if destroy_ptr.is_null() || enumerate_ptr.is_null() || properties2_ptr.is_null() {
                if !destroy_ptr.is_null() {
                    let destroy: VkDestroyInstance = unsafe { std::mem::transmute(destroy_ptr) };
                    unsafe { destroy(instance, ptr::null()) };
                }
                return Err("O loader não expôs todas as funções Vulkan 1.1 necessárias.".into());
            }
            let destroy: VkDestroyInstance = unsafe { std::mem::transmute(destroy_ptr) };
            let enumerate: VkEnumeratePhysicalDevices =
                unsafe { std::mem::transmute(enumerate_ptr) };
            let get_properties2: VkGetPhysicalDeviceProperties2 =
                unsafe { std::mem::transmute(properties2_ptr) };

            let mut count = 0u32;
            let status = unsafe { enumerate(instance, &mut count, ptr::null_mut()) };
            if status != 0 || count == 0 {
                unsafe { destroy(instance, ptr::null()) };
                return Err(if status != 0 {
                    format!("vkEnumeratePhysicalDevices falhou (VkResult {status}).")
                } else {
                    "O Vulkan não enumerou dispositivos físicos.".into()
                });
            }
            let mut devices = vec![ptr::null_mut(); count as usize];
            let status = unsafe { enumerate(instance, &mut count, devices.as_mut_ptr()) };
            if status != 0 {
                unsafe { destroy(instance, ptr::null()) };
                return Err(format!("A enumeração Vulkan falhou (VkResult {status})."));
            }
            devices.truncate(count as usize);

            let mut matched_version = None;
            let mut ambiguous = false;
            for device in devices {
                let mut id = VkPhysicalDeviceIdProperties {
                    s_type: 1_000_071_004,
                    p_next: ptr::null_mut(),
                    device_uuid: [0; 16],
                    driver_uuid: [0; 16],
                    device_luid: [0; 8],
                    device_node_mask: 0,
                    device_luid_valid: 0,
                };
                let mut properties = VkPhysicalDeviceProperties2 {
                    s_type: 1_000_059_001,
                    p_next: (&mut id as *mut VkPhysicalDeviceIdProperties).cast(),
                    properties: [0; 128],
                };
                unsafe { get_properties2(device, &mut properties) };
                if id.device_luid_valid != 0 && id.device_luid == expected_luid {
                    if matched_version.is_some() {
                        ambiguous = true;
                        break;
                    }
                    let version = unsafe { *(properties.properties.as_ptr().cast::<u32>()) };
                    matched_version = Some(version);
                }
            }
            unsafe { destroy(instance, ptr::null()) };

            if ambiguous {
                return Err(
                    "Mais de um dispositivo Vulkan corresponde ao LUID do adaptador DXGI.".into(),
                );
            }
            let version = matched_version.ok_or_else(|| {
                "Nenhum dispositivo Vulkan pôde ser associado ao adaptador DXGI pelo LUID válido.".to_string()
            })?;
            if version >> 22 < 1 {
                return Err(
                    "O dispositivo associado não informou uma versão Vulkan válida.".into(),
                );
            }
            Ok(vulkan_api_version(version))
        })();

        unsafe { FreeLibrary(module) };
        match result {
            Ok(version) => GraphicsApiInfo {
                api: "vulkan".into(),
                version: observed(
                    version,
                    "Vulkan / vkGetPhysicalDeviceProperties2",
                    "VkPhysicalDeviceProperties.apiVersion (associação por VkPhysicalDeviceIDProperties.deviceLUID)",
                    at,
                ),
                feature_level: not_applicable(at, "Vulkan não utiliza feature level Direct3D."),
                extensions: Vec::new(),
                gl_vendor: None,
                gl_renderer: None,
                glsl_version: None,
            },
            Err(reason) => unavailable_api(&reason),
        }
    }

    fn compute_api_unavailable(api: &str, at: &str, reason: &str) -> ComputeApiInfo {
        ComputeApiInfo {
            api: api.into(),
            version: unavailable(at, reason),
            driver_version: None,
            device_name: None,
            extensions: Vec::new(),
        }
    }

    fn compute_luid_matches(candidate: &[u8; 8], expected: &[u8; 8]) -> bool {
        candidate == expected
    }

    fn cuda_driver_api_version(version: i32) -> Option<String> {
        if version <= 0 {
            return None;
        }
        let major = version / 1000;
        let minor = (version % 1000) / 10;
        (major > 0).then(|| format!("{major}.{minor}"))
    }

    fn query_opencl_capabilities(
        expected_luid: [u8; 8],
        expected_adapter_name: &str,
        expected_vendor_id: u32,
        at: &str,
    ) -> ComputeApiInfo {
        type ClPlatformId = *mut c_void;
        type ClDeviceId = *mut c_void;
        type ClGetPlatformIds = unsafe extern "system" fn(u32, *mut ClPlatformId, *mut u32) -> i32;
        type ClGetDeviceIds =
            unsafe extern "system" fn(ClPlatformId, u64, u32, *mut ClDeviceId, *mut u32) -> i32;
        type ClGetDeviceInfo =
            unsafe extern "system" fn(ClDeviceId, u32, usize, *mut c_void, *mut usize) -> i32;

        const CL_SUCCESS: i32 = 0;
        const CL_DEVICE_NOT_FOUND: i32 = -1;
        const CL_DEVICE_VENDOR_ID: u32 = 0x1001;
        const CL_DEVICE_NAME: u32 = 0x102B;
        const CL_DEVICE_BOARD_NAME_AMD: u32 = 0x4038;
        const CL_DRIVER_VERSION: u32 = 0x102D;
        const CL_DEVICE_VERSION: u32 = 0x102F;
        const CL_DEVICE_EXTENSIONS: u32 = 0x1030;
        const CL_DEVICE_LUID_VALID_KHR: u32 = 0x106C;
        const CL_DEVICE_LUID_KHR: u32 = 0x106D;

        let module = unsafe { LoadLibraryW(wide("OpenCL.dll").as_ptr()) };
        if module == 0 {
            return compute_api_unavailable(
                "opencl",
                at,
                "O loader OpenCL (OpenCL.dll) não está disponível.",
            );
        }

        let result = (|| -> Result<(String, String, String, Vec<String>, String), String> {
            let platform_ptr = unsafe { get_proc_address(module, b"clGetPlatformIDs\0".as_ptr()) };
            let device_ptr = unsafe { get_proc_address(module, b"clGetDeviceIDs\0".as_ptr()) };
            let info_ptr = unsafe { get_proc_address(module, b"clGetDeviceInfo\0".as_ptr()) };
            if platform_ptr.is_null() || device_ptr.is_null() || info_ptr.is_null() {
                return Err(
                    "O loader OpenCL não expôs as funções de enumeração necessárias.".into(),
                );
            }
            let get_platforms: ClGetPlatformIds = unsafe { std::mem::transmute(platform_ptr) };
            let get_devices: ClGetDeviceIds = unsafe { std::mem::transmute(device_ptr) };
            let get_info: ClGetDeviceInfo = unsafe { std::mem::transmute(info_ptr) };

            let mut platform_count = 0u32;
            let status = unsafe { get_platforms(0, ptr::null_mut(), &mut platform_count) };
            if status != CL_SUCCESS || platform_count == 0 {
                return Err(format!(
                    "OpenCL não enumerou plataformas (clGetPlatformIDs: {status})."
                ));
            }
            let mut platforms = vec![ptr::null_mut(); platform_count as usize];
            let status =
                unsafe { get_platforms(platform_count, platforms.as_mut_ptr(), ptr::null_mut()) };
            if status != CL_SUCCESS {
                return Err(format!(
                    "A enumeração de plataformas OpenCL falhou ({status})."
                ));
            }

            let read_string = |device: ClDeviceId, key: u32| -> Result<String, String> {
                let mut size = 0usize;
                let status = unsafe { get_info(device, key, 0, ptr::null_mut(), &mut size) };
                if status != CL_SUCCESS || size == 0 || size > 1024 * 1024 {
                    return Err(format!(
                        "clGetDeviceInfo(0x{key:04X}) não informou tamanho válido ({status})."
                    ));
                }
                let mut bytes = vec![0u8; size];
                let status = unsafe {
                    get_info(
                        device,
                        key,
                        size,
                        bytes.as_mut_ptr().cast(),
                        ptr::null_mut(),
                    )
                };
                if status != CL_SUCCESS {
                    return Err(format!("clGetDeviceInfo(0x{key:04X}) falhou ({status})."));
                }
                while bytes.last() == Some(&0) {
                    bytes.pop();
                }
                let value = String::from_utf8_lossy(&bytes).trim().to_string();
                if value.is_empty() {
                    Err(format!(
                        "clGetDeviceInfo(0x{key:04X}) retornou texto vazio."
                    ))
                } else {
                    Ok(value)
                }
            };

            let mut luid_matches = Vec::new();
            let mut name_matches = Vec::new();
            for platform in platforms {
                let mut device_count = 0u32;
                let status = unsafe {
                    get_devices(
                        platform,
                        0xFFFF_FFFFu64,
                        0,
                        ptr::null_mut(),
                        &mut device_count,
                    )
                };
                if status == CL_DEVICE_NOT_FOUND || device_count == 0 {
                    continue;
                }
                if status != CL_SUCCESS {
                    continue;
                }
                let mut devices = vec![ptr::null_mut(); device_count as usize];
                let status = unsafe {
                    get_devices(
                        platform,
                        0xFFFF_FFFFu64,
                        device_count,
                        devices.as_mut_ptr(),
                        ptr::null_mut(),
                    )
                };
                if status != CL_SUCCESS {
                    continue;
                }
                for device in devices {
                    let device_name = read_string(device, CL_DEVICE_NAME).ok();
                    // AMD's OpenCL runtime may expose an internal ASIC name in
                    // CL_DEVICE_NAME (for example, gfx*). BOARD_NAME provides
                    // the user-facing adapter name and is queried only as an
                    // optional AMD extension.
                    let board_name = read_string(device, CL_DEVICE_BOARD_NAME_AMD).ok();
                    let mut vendor_id = 0u32;
                    let vendor_status = unsafe {
                        get_info(
                            device,
                            CL_DEVICE_VENDOR_ID,
                            std::mem::size_of::<u32>(),
                            (&mut vendor_id as *mut u32).cast(),
                            ptr::null_mut(),
                        )
                    };
                    let name_association =
                        if vendor_status == CL_SUCCESS && vendor_id == expected_vendor_id {
                            if device_name.as_deref().is_some_and(|name| {
                                graphics_renderer_matches(name, expected_adapter_name)
                            }) {
                                Some("CL_DEVICE_VENDOR_ID + CL_DEVICE_NAME")
                            } else if board_name.as_deref().is_some_and(|name| {
                                graphics_renderer_matches(name, expected_adapter_name)
                            }) {
                                Some("CL_DEVICE_VENDOR_ID + CL_DEVICE_BOARD_NAME_AMD")
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                    let mut luid_valid = 0u32;
                    let valid_status = unsafe {
                        get_info(
                            device,
                            CL_DEVICE_LUID_VALID_KHR,
                            std::mem::size_of::<u32>(),
                            (&mut luid_valid as *mut u32).cast(),
                            ptr::null_mut(),
                        )
                    };
                    let mut matched_luid = false;
                    if valid_status == CL_SUCCESS && luid_valid != 0 {
                        let mut luid = [0u8; 8];
                        let luid_status = unsafe {
                            get_info(
                                device,
                                CL_DEVICE_LUID_KHR,
                                luid.len(),
                                luid.as_mut_ptr().cast(),
                                ptr::null_mut(),
                            )
                        };
                        matched_luid = luid_status == CL_SUCCESS
                            && compute_luid_matches(&luid, &expected_luid);
                    }
                    if matched_luid {
                        let version = read_string(device, CL_DEVICE_VERSION)?;
                        let driver = read_string(device, CL_DRIVER_VERSION)?;
                        let name = device_name.clone().unwrap_or_default();
                        let extensions = read_string(device, CL_DEVICE_EXTENSIONS)
                            .unwrap_or_default()
                            .split_ascii_whitespace()
                            .map(str::to_string)
                            .collect::<Vec<_>>();
                        luid_matches.push((
                            version,
                            driver,
                            name,
                            extensions,
                            "CL_DEVICE_LUID_KHR".to_string(),
                        ));
                    } else if let Some(association) = name_association {
                        let version = read_string(device, CL_DEVICE_VERSION)?;
                        let driver = read_string(device, CL_DRIVER_VERSION)?;
                        let name = device_name.unwrap_or_default();
                        let extensions = read_string(device, CL_DEVICE_EXTENSIONS)
                            .unwrap_or_default()
                            .split_ascii_whitespace()
                            .map(str::to_string)
                            .collect::<Vec<_>>();
                        name_matches.push((
                            version,
                            driver,
                            name,
                            extensions,
                            association.to_string(),
                        ));
                    }
                }
            }
            if luid_matches.len() == 1 {
                return Ok(luid_matches.remove(0));
            }
            if luid_matches.len() > 1 {
                return Err("Mais de um dispositivo OpenCL corresponde ao LUID do adaptador DXGI; associação ambígua.".into());
            }
            match name_matches.len() {
                0 => Err("Nenhum dispositivo OpenCL pôde ser associado ao adaptador DXGI por LUID ou pela combinação de fabricante PCI e nome exato do adaptador.".into()),
                1 => Ok(name_matches.remove(0)),
                _ => Err("Mais de um dispositivo OpenCL corresponde ao fabricante PCI e nome do adaptador; associação ambígua.".into()),
            }
        })();

        unsafe { FreeLibrary(module) };
        match result {
            Ok((version, driver, name, extensions, association)) => ComputeApiInfo {
                api: "opencl".into(),
                version: observed(
                    version,
                    "OpenCL / clGetDeviceInfo",
                    &format!("CL_DEVICE_VERSION (associação por {association})"),
                    at,
                ),
                driver_version: Some(observed(
                    driver,
                    "OpenCL / clGetDeviceInfo",
                    "CL_DRIVER_VERSION",
                    at,
                )),
                device_name: Some(observed(
                    name,
                    "OpenCL / clGetDeviceInfo",
                    "CL_DEVICE_NAME",
                    at,
                )),
                extensions,
            },
            Err(reason) => compute_api_unavailable("opencl", at, &reason),
        }
    }

    fn query_cuda_capabilities(expected_luid: [u8; 8], at: &str) -> ComputeApiInfo {
        type CuInit = unsafe extern "system" fn(u32) -> i32;
        type CuDeviceGetCount = unsafe extern "system" fn(*mut i32) -> i32;
        type CuDeviceGet = unsafe extern "system" fn(*mut i32, i32) -> i32;
        type CuDeviceGetLuid = unsafe extern "system" fn(*mut i8, *mut u32, i32) -> i32;
        type CuDeviceGetName = unsafe extern "system" fn(*mut i8, i32, i32) -> i32;
        type CuDriverGetVersion = unsafe extern "system" fn(*mut i32) -> i32;

        let module = unsafe { LoadLibraryW(wide("nvcuda.dll").as_ptr()) };
        if module == 0 {
            return compute_api_unavailable(
                "cuda",
                at,
                "O driver CUDA (nvcuda.dll) não está disponível para este adaptador NVIDIA.",
            );
        }

        let result = (|| -> Result<(String, String), String> {
            let symbol = |name: &'static [u8]| unsafe { get_proc_address(module, name.as_ptr()) };
            let init_ptr = symbol(b"cuInit\0");
            let count_ptr = symbol(b"cuDeviceGetCount\0");
            let get_ptr = symbol(b"cuDeviceGet\0");
            let luid_ptr = symbol(b"cuDeviceGetLuid\0");
            let name_ptr = symbol(b"cuDeviceGetName\0");
            let version_ptr = symbol(b"cuDriverGetVersion\0");
            if [
                init_ptr,
                count_ptr,
                get_ptr,
                luid_ptr,
                name_ptr,
                version_ptr,
            ]
            .iter()
            .any(|pointer| pointer.is_null())
            {
                return Err("O driver NVIDIA não expôs todas as funções CUDA necessárias, incluindo cuDeviceGetLuid.".into());
            }
            let init: CuInit = unsafe { std::mem::transmute(init_ptr) };
            let get_count: CuDeviceGetCount = unsafe { std::mem::transmute(count_ptr) };
            let get_device: CuDeviceGet = unsafe { std::mem::transmute(get_ptr) };
            let get_luid: CuDeviceGetLuid = unsafe { std::mem::transmute(luid_ptr) };
            let get_name: CuDeviceGetName = unsafe { std::mem::transmute(name_ptr) };
            let get_version: CuDriverGetVersion = unsafe { std::mem::transmute(version_ptr) };

            let status = unsafe { init(0) };
            if status != 0 {
                return Err(format!("cuInit falhou (CUDA_ERROR {status})."));
            }
            let mut count = 0i32;
            let status = unsafe { get_count(&mut count) };
            if status != 0 || count <= 0 {
                return Err(format!(
                    "cuDeviceGetCount não enumerou GPUs CUDA (CUDA_ERROR {status})."
                ));
            }
            let mut driver_version = 0i32;
            let status = unsafe { get_version(&mut driver_version) };
            if status != 0 {
                return Err(format!("cuDriverGetVersion falhou (CUDA_ERROR {status})."));
            }
            let version = cuda_driver_api_version(driver_version)
                .ok_or_else(|| "O driver CUDA retornou versão inválida.".to_string())?;

            let mut matched_name = None;
            for ordinal in 0..count {
                let mut device = 0i32;
                if unsafe { get_device(&mut device, ordinal) } != 0 {
                    continue;
                }
                let mut luid = [0i8; 8];
                let mut node_mask = 0u32;
                if unsafe { get_luid(luid.as_mut_ptr(), &mut node_mask, device) } != 0 {
                    continue;
                }
                let luid = luid.map(|byte| byte as u8);
                if !compute_luid_matches(&luid, &expected_luid) {
                    continue;
                }
                if matched_name.is_some() {
                    return Err("Mais de um dispositivo CUDA corresponde ao LUID do adaptador DXGI; associação ambígua.".into());
                }
                let mut name = [0i8; 256];
                let status = unsafe { get_name(name.as_mut_ptr(), name.len() as i32, device) };
                if status != 0 {
                    return Err(format!("cuDeviceGetName falhou (CUDA_ERROR {status})."));
                }
                let length = name
                    .iter()
                    .position(|byte| *byte == 0)
                    .unwrap_or(name.len());
                let bytes = name[..length]
                    .iter()
                    .map(|byte| *byte as u8)
                    .collect::<Vec<_>>();
                matched_name = Some(String::from_utf8_lossy(&bytes).trim().to_string());
            }
            let name = matched_name.ok_or_else(|| {
                "Nenhum dispositivo CUDA pôde ser associado ao adaptador DXGI pelo LUID."
                    .to_string()
            })?;
            Ok((version, name))
        })();

        unsafe { FreeLibrary(module) };
        match result {
            Ok((version, name)) => ComputeApiInfo {
                api: "cuda".into(),
                version: observed(
                    version,
                    "CUDA Driver API",
                    "cuDriverGetVersion (associação por cuDeviceGetLuid)",
                    at,
                ),
                driver_version: None,
                device_name: Some(observed(name, "CUDA Driver API", "cuDeviceGetName", at)),
                extensions: Vec::new(),
            },
            Err(reason) => compute_api_unavailable("cuda", at, &reason),
        }
    }

    #[derive(Debug)]
    struct OpenGlProbe {
        vendor: String,
        renderer: String,
        version: String,
        shading_language_version: String,
        extensions: Vec<String>,
    }

    fn normalize_graphics_name(value: &str) -> String {
        value
            .to_ascii_lowercase()
            .replace("(r)", "")
            .replace("(tm)", "")
            .chars()
            .filter(|character| character.is_ascii_alphanumeric())
            .collect()
    }

    fn graphics_renderer_matches(renderer: &str, adapter_name: &str) -> bool {
        let renderer = normalize_graphics_name(renderer);
        let adapter = normalize_graphics_name(adapter_name);
        adapter.len() >= 8
            && (renderer == adapter || renderer.contains(&adapter) || adapter.contains(&renderer))
    }

    fn query_opengl_default_context() -> Result<OpenGlProbe, String> {
        use std::ffi::CStr;

        type WndProc = unsafe extern "system" fn(isize, u32, usize, isize) -> isize;
        #[repr(C)]
        struct WndClassW {
            style: u32,
            wnd_proc: Option<WndProc>,
            class_extra: i32,
            window_extra: i32,
            instance: isize,
            icon: isize,
            cursor: isize,
            background: isize,
            menu_name: *const u16,
            class_name: *const u16,
        }
        #[repr(C)]
        struct PixelFormatDescriptor {
            size: u16,
            version: u16,
            flags: u32,
            pixel_type: u8,
            color_bits: u8,
            red_bits: u8,
            red_shift: u8,
            green_bits: u8,
            green_shift: u8,
            blue_bits: u8,
            blue_shift: u8,
            alpha_bits: u8,
            alpha_shift: u8,
            accum_bits: u8,
            accum_red_bits: u8,
            accum_green_bits: u8,
            accum_blue_bits: u8,
            accum_alpha_bits: u8,
            depth_bits: u8,
            stencil_bits: u8,
            aux_buffers: u8,
            layer_type: u8,
            reserved: u8,
            layer_mask: u32,
            visible_mask: u32,
            damage_mask: u32,
        }

        #[link(name = "user32")]
        unsafe extern "system" {
            fn RegisterClassW(class: *const WndClassW) -> u16;
            fn UnregisterClassW(class_name: *const u16, instance: isize) -> i32;
            fn CreateWindowExW(
                ex_style: u32,
                class_name: *const u16,
                window_name: *const u16,
                style: u32,
                x: i32,
                y: i32,
                width: i32,
                height: i32,
                parent: isize,
                menu: isize,
                instance: isize,
                parameter: *const c_void,
            ) -> isize;
            fn DefWindowProcW(window: isize, message: u32, wparam: usize, lparam: isize) -> isize;
            fn DestroyWindow(window: isize) -> i32;
        }
        #[link(name = "gdi32")]
        unsafe extern "system" {
            fn GetDC(window: isize) -> isize;
            fn ReleaseDC(window: isize, dc: isize) -> i32;
            fn ChoosePixelFormat(dc: isize, descriptor: *const PixelFormatDescriptor) -> i32;
            fn SetPixelFormat(
                dc: isize,
                format: i32,
                descriptor: *const PixelFormatDescriptor,
            ) -> i32;
        }
        #[link(name = "opengl32")]
        unsafe extern "system" {
            fn wglCreateContext(dc: isize) -> isize;
            fn wglMakeCurrent(dc: isize, context: isize) -> i32;
            fn wglDeleteContext(context: isize) -> i32;
            fn glGetString(name: u32) -> *const u8;
        }

        unsafe extern "system" fn window_proc(
            window: isize,
            message: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize {
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }

        const CLASS_NAME: &[u16] = &[
            81, 66, 111, 97, 79, 112, 101, 110, 71, 76, 80, 114, 111, 98, 101, 0,
        ];
        const GL_VENDOR: u32 = 0x1F00;
        const GL_RENDERER: u32 = 0x1F01;
        const GL_VERSION: u32 = 0x1F02;
        const GL_EXTENSIONS: u32 = 0x1F03;
        const GL_SHADING_LANGUAGE_VERSION: u32 = 0x8B8C;

        let instance = unsafe { GetModuleHandleW(ptr::null()) };
        if instance == 0 {
            return Err("GetModuleHandleW não retornou o módulo do processo.".into());
        }
        let class = WndClassW {
            style: 0x0020, // CS_OWNDC
            wnd_proc: Some(window_proc),
            class_extra: 0,
            window_extra: 0,
            instance,
            icon: 0,
            cursor: 0,
            background: 0,
            menu_name: ptr::null(),
            class_name: CLASS_NAME.as_ptr(),
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            return Err("RegisterClassW falhou ao preparar o contexto OpenGL temporário.".into());
        }

        let result = (|| -> Result<OpenGlProbe, String> {
            let window = unsafe {
                CreateWindowExW(
                    0,
                    CLASS_NAME.as_ptr(),
                    CLASS_NAME.as_ptr(),
                    0,
                    0,
                    0,
                    1,
                    1,
                    0,
                    0,
                    instance,
                    ptr::null(),
                )
            };
            if window == 0 {
                return Err("CreateWindowExW falhou ao criar a janela OpenGL oculta.".into());
            }
            let result = (|| -> Result<OpenGlProbe, String> {
                let dc = unsafe { GetDC(window) };
                if dc == 0 {
                    return Err("GetDC falhou para a janela OpenGL temporária.".into());
                }
                let result = (|| -> Result<OpenGlProbe, String> {
                    let descriptor = PixelFormatDescriptor {
                        size: std::mem::size_of::<PixelFormatDescriptor>() as u16,
                        version: 1,
                        flags: 0x00000004 | 0x00000020, // PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL
                        pixel_type: 0,
                        color_bits: 24,
                        red_bits: 0,
                        red_shift: 0,
                        green_bits: 0,
                        green_shift: 0,
                        blue_bits: 0,
                        blue_shift: 0,
                        alpha_bits: 0,
                        alpha_shift: 0,
                        accum_bits: 0,
                        accum_red_bits: 0,
                        accum_green_bits: 0,
                        accum_blue_bits: 0,
                        accum_alpha_bits: 0,
                        depth_bits: 24,
                        stencil_bits: 8,
                        aux_buffers: 0,
                        layer_type: 0,
                        reserved: 0,
                        layer_mask: 0,
                        visible_mask: 0,
                        damage_mask: 0,
                    };
                    let format = unsafe { ChoosePixelFormat(dc, &descriptor) };
                    if format == 0 || unsafe { SetPixelFormat(dc, format, &descriptor) } == 0 {
                        return Err("Não foi possível configurar o formato de pixel OpenGL.".into());
                    }
                    let context = unsafe { wglCreateContext(dc) };
                    if context == 0 {
                        return Err(
                            "wglCreateContext falhou; o driver não criou um contexto OpenGL."
                                .into(),
                        );
                    }
                    let current = unsafe { wglMakeCurrent(dc, context) };
                    if current == 0 {
                        unsafe { wglDeleteContext(context) };
                        return Err("wglMakeCurrent falhou ao ativar o contexto OpenGL.".into());
                    }
                    let read_string = |token| -> Result<String, String> {
                        let value = unsafe { glGetString(token) };
                        if value.is_null() {
                            return Err(format!("glGetString(0x{token:04X}) não retornou dados."));
                        }
                        let text = unsafe { CStr::from_ptr(value.cast()) }
                            .to_string_lossy()
                            .trim()
                            .to_string();
                        if text.is_empty() {
                            Err(format!("glGetString(0x{token:04X}) retornou texto vazio."))
                        } else {
                            Ok(text)
                        }
                    };
                    let probe = (|| -> Result<OpenGlProbe, String> {
                        let vendor = read_string(GL_VENDOR)?;
                        let renderer = read_string(GL_RENDERER)?;
                        let version = read_string(GL_VERSION)?;
                        let shading_language_version = read_string(GL_SHADING_LANGUAGE_VERSION)?;
                        let extensions = read_string(GL_EXTENSIONS)
                            .unwrap_or_default()
                            .split_ascii_whitespace()
                            .map(str::to_string)
                            .collect::<Vec<_>>();
                        Ok(OpenGlProbe {
                            vendor,
                            renderer,
                            version,
                            shading_language_version,
                            extensions,
                        })
                    })();
                    unsafe {
                        wglMakeCurrent(0, 0);
                        wglDeleteContext(context);
                    }
                    probe
                })();
                unsafe { ReleaseDC(window, dc) };
                result
            })();
            unsafe { DestroyWindow(window) };
            result
        })();
        unsafe { UnregisterClassW(CLASS_NAME.as_ptr(), instance) };
        result
    }

    fn associate_opengl_with_adapters(adapters: &mut [GpuAdapterInfo], at: &str) -> bool {
        let probe = match query_opengl_default_context() {
            Ok(probe) => probe,
            Err(reason) => {
                for adapter in adapters.iter_mut() {
                    if adapter.adapter_kind.value != Some(GpuAdapterKind::Virtual) {
                        adapter.graphics_apis.push(GraphicsApiInfo {
                            api: "opengl".into(),
                            version: unavailable(at, &reason),
                            feature_level: not_applicable(
                                at,
                                "OpenGL não utiliza feature level Direct3D.",
                            ),
                            extensions: Vec::new(),
                            gl_vendor: None,
                            gl_renderer: None,
                            glsl_version: None,
                        });
                    }
                }
                return false;
            }
        };
        let renderer = normalize_graphics_name(&probe.renderer);
        let matches = adapters
            .iter()
            .enumerate()
            .filter_map(|(index, adapter)| {
                let name = adapter.name.value.as_deref()?;
                graphics_renderer_matches(&renderer, name).then_some(index)
            })
            .collect::<Vec<_>>();

        if matches.len() == 1 {
            let matched = matches[0];
            adapters[matched].graphics_apis.push(GraphicsApiInfo {
                api: "opengl".into(),
                version: observed(
                    probe.version,
                    "OpenGL / WGL + glGetString",
                    "GL_VERSION (associação por correspondência única de GL_RENDERER com o nome do adaptador)",
                    at,
                ),
                feature_level: not_applicable(
                    at,
                    "OpenGL não utiliza feature level Direct3D.",
                ),
                extensions: probe.extensions,
                gl_vendor: Some(observed(
                    probe.vendor,
                    "OpenGL / WGL + glGetString",
                    "GL_VENDOR",
                    at,
                )),
                gl_renderer: Some(observed(
                    probe.renderer,
                    "OpenGL / WGL + glGetString",
                    "GL_RENDERER (associação do adaptador)",
                    at,
                )),
                glsl_version: Some(observed(
                    probe.shading_language_version,
                    "OpenGL / WGL + glGetString",
                    "GL_SHADING_LANGUAGE_VERSION",
                    at,
                )),
            });
            true
        } else {
            let reason = if matches.is_empty() {
                format!(
                    "O contexto WGL informou renderer '{}' (fabricante '{}'), mas ele não correspondeu de forma inequívoca ao nome de nenhum adaptador listado.",
                    probe.renderer, probe.vendor
                )
            } else {
                format!(
                    "O renderer OpenGL '{}' corresponde a mais de um adaptador; associação ambígua.",
                    probe.renderer
                )
            };
            for adapter in adapters.iter_mut() {
                if adapter.adapter_kind.value != Some(GpuAdapterKind::Virtual) {
                    adapter.graphics_apis.push(GraphicsApiInfo {
                        api: "opengl".into(),
                        version: unavailable(at, &reason),
                        feature_level: not_applicable(
                            at,
                            "OpenGL não utiliza feature level Direct3D.",
                        ),
                        extensions: Vec::new(),
                        gl_vendor: None,
                        gl_renderer: None,
                        glsl_version: None,
                    });
                }
            }
            false
        }
    }

    fn inspect_gpu_adapter(pnp_device_id: &str) -> Result<GpuAdapterDetails, String> {
        use ::windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
        use ::windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};

        #[repr(C)]
        #[derive(Clone, Copy, Default)]
        struct Luid {
            low_part: u32,
            high_part: i32,
        }

        #[repr(C)]
        struct OpenAdapterFromLuid {
            adapter_luid: Luid,
            adapter: u32,
        }

        #[repr(C)]
        struct QueryAdapterInfo {
            adapter: u32,
            query_type: u32,
            private_data: *mut std::ffi::c_void,
            private_data_size: u32,
        }

        #[repr(C)]
        struct CloseAdapter {
            adapter: u32,
        }

        #[link(name = "gdi32")]
        extern "system" {
            #[link_name = "D3DKMTOpenAdapterFromLuid"]
            fn open_adapter_from_luid(data: *mut OpenAdapterFromLuid) -> i32;
            #[link_name = "D3DKMTQueryAdapterInfo"]
            fn query_adapter_info(data: *const QueryAdapterInfo) -> i32;
            #[link_name = "D3DKMTCloseAdapter"]
            fn close_adapter(data: *const CloseAdapter) -> i32;
        }

        let normalized_pnp = normalize_pnp_device_id(pnp_device_id);
        if ["ROOT\\", "SWD\\", "VMBUS\\"]
            .iter()
            .any(|prefix| normalized_pnp.starts_with(prefix))
        {
            return Ok(GpuAdapterDetails {
                kind: GpuAdapterKind::Virtual,
                dedicated_memory_bytes: 0,
                shared_memory_bytes: 0,
                is_primary: false,
                active_outputs: 0,
                graphics_apis: Vec::new(),
                compute_apis: Vec::new(),
                video_codecs: Vec::new(),
            });
        }

        fn pci_component(value: &str, prefix: &str, digits: usize) -> Option<u32> {
            normalize_pnp_device_id(value)
                .split(['\\', '&'])
                .find_map(|part| part.strip_prefix(prefix))
                .filter(|part| part.len() == digits && part.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|part| u32::from_str_radix(part, 16).ok())
        }

        let vendor_id = pci_component(pnp_device_id, "VEN_", 4)
            .ok_or_else(|| "Vendor ID PCI não pôde ser extraído do PNPDeviceID.".to_string())?;
        let device_id = pci_component(pnp_device_id, "DEV_", 4)
            .ok_or_else(|| "Device ID PCI não pôde ser extraído do PNPDeviceID.".to_string())?;
        let subsystem_id = pci_component(pnp_device_id, "SUBSYS_", 8)
            .ok_or_else(|| "Subsystem ID PCI não pôde ser extraído do PNPDeviceID.".to_string())?;

        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
            .map_err(|error| format!("CreateDXGIFactory1 falhou: {error}"))?;

        let mut matching_luid: Option<Luid> = None;
        let mut matching_desc = None;
        let mut matching_name = None;
        let mut matching_adapter = None;
        for index in 0..128 {
            let adapter = match unsafe { factory.EnumAdapters1(index) } {
                Ok(adapter) => adapter,
                Err(_) => break,
            };
            let desc = unsafe { adapter.GetDesc1() }
                .map_err(|error| format!("IDXGIAdapter1::GetDesc1 falhou: {error}"))?;

            if desc.VendorId != vendor_id
                || desc.DeviceId != device_id
                || desc.SubSysId != subsystem_id
            {
                continue;
            }

            if let Some(first_luid) = matching_luid {
                let name_end = desc
                    .Description
                    .iter()
                    .position(|unit| *unit == 0)
                    .unwrap_or(desc.Description.len());
                let current_name = String::from_utf16_lossy(&desc.Description[..name_end]);
                let current_luid = Luid {
                    low_part: desc.AdapterLuid.LowPart,
                    high_part: desc.AdapterLuid.HighPart,
                };

                // Em GPUs NVIDIA, o CUDA pode identificar qual dos LUIDs DXGI
                // representa o dispositivo físico. Só desempata com uma
                // correspondência exata retornada por cuDeviceGetLuid.
                if vendor_id == 0x10DE {
                    let cuda_checked_at = now_utc().ok_or_else(|| {
                        "Não foi possível obter o horário da validação CUDA.".to_string()
                    })?;
                    let first_cuda = query_cuda_capabilities(
                        dxgi_luid_bytes(first_luid.low_part, first_luid.high_part),
                        &cuda_checked_at,
                    );
                    let current_cuda = query_cuda_capabilities(
                        dxgi_luid_bytes(current_luid.low_part, current_luid.high_part),
                        &cuda_checked_at,
                    );
                    let first_matches = first_cuda.version.state == InventoryValueState::Available;
                    let current_matches =
                        current_cuda.version.state == InventoryValueState::Available;

                    match (first_matches, current_matches) {
                        (true, false) => break,
                        (false, true) => {
                            matching_luid = Some(current_luid);
                            matching_desc =
                                Some((desc.DedicatedVideoMemory, desc.SharedSystemMemory));
                            matching_name = Some(current_name);
                            matching_adapter = Some(adapter);
                            break;
                        }
                        _ => {
                            let first_name =
                                matching_name.as_deref().unwrap_or("nome indisponível");
                            let first_cuda_note = first_cuda
                                .version
                                .note
                                .as_deref()
                                .unwrap_or("sem detalhe informado");
                            let current_cuda_note = current_cuda
                                .version
                                .note
                                .as_deref()
                                .unwrap_or("sem detalhe informado");
                            return Err(format!(
                                "Associação DXGI continua ambígua após validação CUDA: VEN_{:04X}, DEV_{:04X}, SUBSYS_{:08X}. Primeiro: '{}' (LUID {:08X}:{:08X}, CUDA correspondente: {}, detalhe: {}). Segundo: '{}' (LUID {:08X}:{:08X}, CUDA correspondente: {}, detalhe: {}).",
                                vendor_id,
                                device_id,
                                subsystem_id,
                                first_name,
                                first_luid.high_part as u32,
                                first_luid.low_part,
                                first_matches,
                                first_cuda_note,
                                current_name,
                                current_luid.high_part as u32,
                                current_luid.low_part,
                                current_matches,
                                current_cuda_note
                            ));
                        }
                    }
                } else {
                    let first_name = matching_name.as_deref().unwrap_or("nome indisponível");
                    return Err(format!(
                        "Associação DXGI ambígua: {} candidatos correspondem a VEN_{:04X}, DEV_{:04X}, SUBSYS_{:08X}. Primeiro: '{}' (LUID {:08X}:{:08X}); outro: '{}' (LUID {:08X}:{:08X}).",
                        2,
                        vendor_id,
                        device_id,
                        subsystem_id,
                        first_name,
                        first_luid.high_part as u32,
                        first_luid.low_part,
                        current_name,
                        current_luid.high_part as u32,
                        current_luid.low_part
                    ));
                }
            }

            matching_luid = Some(Luid {
                low_part: desc.AdapterLuid.LowPart,
                high_part: desc.AdapterLuid.HighPart,
            });
            matching_desc = Some((desc.DedicatedVideoMemory, desc.SharedSystemMemory));
            let name_end = desc
                .Description
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(desc.Description.len());
            matching_name = Some(String::from_utf16_lossy(&desc.Description[..name_end]));
            matching_adapter = Some(adapter);
        }

        let adapter_luid = matching_luid.ok_or_else(|| {
            "Nenhum adaptador DXGI corresponde aos IDs VEN, DEV e SUBSYS do PNPDeviceID."
                .to_string()
        })?;

        let mut open = OpenAdapterFromLuid {
            adapter_luid,
            adapter: 0,
        };
        let open_status = unsafe { open_adapter_from_luid(&mut open) };
        if open_status != 0 {
            return Err(format!(
                "D3DKMTOpenAdapterFromLuid falhou: NTSTATUS 0x{:08X}",
                open_status as u32
            ));
        }

        let mut flags = 0u32;
        let query = QueryAdapterInfo {
            adapter: open.adapter,
            query_type: 15, // KMTQAITYPE_ADAPTERTYPE
            private_data: (&mut flags as *mut u32).cast(),
            private_data_size: std::mem::size_of::<u32>() as u32,
        };
        let query_status = unsafe { query_adapter_info(&query) };
        let close = CloseAdapter {
            adapter: open.adapter,
        };
        let _ = unsafe { close_adapter(&close) };

        if query_status != 0 {
            return Err(format!(
                "D3DKMTQueryAdapterInfo(KMTQAITYPE_ADAPTERTYPE) falhou: NTSTATUS 0x{:08X}",
                query_status as u32
            ));
        }

        let adapter = matching_adapter.ok_or_else(|| {
            "Adaptador DXGI correspondente não permaneceu disponível.".to_string()
        })?;
        let collected_at = now_utc().unwrap_or_default();
        let mut graphics_apis = query_d3d_capabilities(&adapter, &collected_at);
        let expected_luid = dxgi_luid_bytes(adapter_luid.low_part, adapter_luid.high_part);
        graphics_apis.push(query_vulkan_capabilities(expected_luid, &collected_at));
        let adapter_name = matching_name.as_deref().unwrap_or_default();
        let mut compute_apis = vec![query_opencl_capabilities(
            expected_luid,
            adapter_name,
            vendor_id,
            &collected_at,
        )];
        let mut video_codecs = query_video_decode_capabilities(&adapter, &collected_at);
        let encode_capabilities = query_video_encode_capabilities(&adapter, &collected_at);
        for codec in &mut video_codecs {
            if let Some(capability) = encode_capabilities
                .iter()
                .find(|capability| capability.codec == codec.codec)
            {
                codec.encode_supported = capability.enumerated.clone();
                codec.encode_activation_supported = Some(capability.activated.clone());
                codec.encode_input_formats = capability.input_formats.clone();
                codec.encode_output_formats = capability.output_formats.clone();
                codec.encode_format_query_notes = capability.format_query_notes.clone();
            }
        }
        if vendor_id == 0x10DE {
            compute_apis.push(query_cuda_capabilities(expected_luid, &collected_at));
        }
        let mut active_outputs = 0u32;
        let mut is_primary = false;
        for index in 0..64 {
            let output = match unsafe { adapter.EnumOutputs(index) } {
                Ok(output) => output,
                Err(_) => break,
            };
            let output_desc = unsafe { output.GetDesc() }
                .map_err(|error| format!("IDXGIOutput::GetDesc falhou: {error}"))?;
            if !output_desc.AttachedToDesktop.as_bool() {
                continue;
            }
            active_outputs = active_outputs.saturating_add(1);
            let mut monitor_info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(output_desc.Monitor, &mut monitor_info) }.as_bool()
                && monitor_info.dwFlags & 1 != 0
            {
                is_primary = true;
            }
        }

        let (dedicated_memory_bytes, shared_memory_bytes) = matching_desc
            .ok_or_else(|| "DXGI não retornou os dados de memória do adaptador.".to_string())?;
        Ok(GpuAdapterDetails {
            kind: gpu_adapter_kind_from_d3dkmt_flags(flags),
            dedicated_memory_bytes: dedicated_memory_bytes as u64,
            shared_memory_bytes: shared_memory_bytes as u64,
            is_primary,
            active_outputs,
            graphics_apis,
            compute_apis,
            video_codecs,
        })
    }

    pub(super) fn collect_gpu_category() -> Result<CategoryCollection<GpuCategory>, String> {
        use ::windows::core::{w, BSTR, PCWSTR};
        use ::windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize,
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
        };
        use ::windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
        use ::windows::Win32::System::Variant::VARIANT;
        use ::windows::Win32::System::Wmi::{
            IEnumWbemClassObject, IWbemClassObject, IWbemLocator, WbemLocator,
            WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
        };

        fn property_string(object: &IWbemClassObject, name: PCWSTR) -> Option<String> {
            let mut value = VARIANT::default();
            unsafe { object.Get(name, 0, &mut value, None, None) }.ok()?;
            let value = BSTR::try_from(&value).ok()?.to_string().trim().to_string();
            (!value.is_empty()
                && !value.eq_ignore_ascii_case("not supported")
                && !value.eq_ignore_ascii_case("unknown"))
            .then_some(value)
        }

        let started = Instant::now();
        let started_at = now_utc().ok_or_else(|| {
            "Não foi possível obter o horário UTC para iniciar a coleta de GPU.".to_string()
        })?;
        let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let initialized_here = init.is_ok();
        if !initialized_here && init.0 != 0x80010106u32 as i32 {
            return Err(format!(
                "Falha ao inicializar COM para consultar adaptadores de vídeo: {init:?}"
            ));
        }

        let problem_map = pnp_problem_map();
        // Win32_PnPSignedDriver fornece o provedor associado à instância PnP.
        let driver_map = pnp_driver_map();

        let result = (|| -> Result<Vec<GpuAdapterInfo>, String> {
            let locator: IWbemLocator =
                unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER) }
                    .map_err(|error| format!("CoCreateInstance(WbemLocator): {error}"))?;
            let namespace = BSTR::from("ROOT\\CIMV2");
            let empty = BSTR::new();
            let services = unsafe {
                locator.ConnectServer(&namespace, &empty, &empty, &empty, 0, &empty, None)
            }
            .map_err(|error| format!("ConnectServer(Win32_VideoController): {error}"))?;
            unsafe {
                CoSetProxyBlanket(
                    &services,
                    RPC_C_AUTHN_WINNT,
                    RPC_C_AUTHZ_NONE,
                    None,
                    RPC_C_AUTHN_LEVEL_CALL,
                    RPC_C_IMP_LEVEL_IMPERSONATE,
                    None,
                    EOAC_NONE,
                )
            }
            .map_err(|error| format!("CoSetProxyBlanket(Win32_VideoController): {error}"))?;

            let language = BSTR::from("WQL");
            let query = BSTR::from("SELECT * FROM Win32_VideoController");
            let enumerator: IEnumWbemClassObject = unsafe {
                services.ExecQuery(
                    &language,
                    &query,
                    WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                    None,
                )
            }
            .map_err(|error| format!("ExecQuery(Win32_VideoController): {error}"))?;

            let mut adapters = Vec::new();
            loop {
                let mut objects = [None];
                let mut returned = 0;
                let status = unsafe { enumerator.Next(WBEM_INFINITE, &mut objects, &mut returned) };
                if status.is_err() {
                    return Err(format!(
                        "IEnumWbemClassObject::Next(Win32_VideoController): {status:?}"
                    ));
                }
                if returned == 0 {
                    break;
                }
                let Some(object) = objects[0].as_ref() else {
                    continue;
                };

                let name = property_string(object, w!("Name"))
                    .map(|v| observed(v, "WMI/Win32_VideoController", "Name", &started_at))
                    .unwrap_or_else(|| {
                        unavailable(&started_at, "O adaptador não informou o nome.")
                    });
                let vendor = property_string(object, w!("AdapterCompatibility"))
                    .map(|v| {
                        observed(
                            v,
                            "WMI/Win32_VideoController",
                            "AdapterCompatibility",
                            &started_at,
                        )
                    })
                    .unwrap_or_else(|| {
                        unavailable(
                            &started_at,
                            "O provedor WMI não informou a compatibilidade/fabricante.",
                        )
                    });
                let pnp = property_string(object, w!("PNPDeviceID"));
                let device_id = pnp
                    .as_deref()
                    .and_then(pci_device_id)
                    .map(|v| observed(v, "WMI/Win32_VideoController", "PNPDeviceID", &started_at))
                    .unwrap_or_else(|| {
                        unavailable(
                            &started_at,
                            "Device ID não pôde ser extraído do identificador PnP.",
                        )
                    });
                let pnp_problem_code = pnp
                    .as_deref()
                    .map(normalize_pnp_device_id)
                    .and_then(|id| problem_map.get(&id).copied())
                    .flatten();
                let driver_status = pnp_device_state(pnp_problem_code)
                    .map(|value| {
                        observed(
                            value,
                            "WMI/Win32_PnPEntity",
                            "ConfigManagerErrorCode",
                            &started_at,
                        )
                    })
                    .unwrap_or_else(|| {
                        unavailable(
                            &started_at,
                            "O Windows não forneceu código PnP para a instância do adaptador gráfico.",
                        )
                    });
                let driver_problem_code = pnp_problem_code
                    .map(|value| {
                        observed(
                            value,
                            "WMI/Win32_PnPEntity",
                            "ConfigManagerErrorCode",
                            &started_at,
                        )
                    })
                    .unwrap_or_else(|| {
                        unavailable(
                            &started_at,
                            "Código de problema PnP indisponível para o adaptador gráfico.",
                        )
                    });
                let pnp_device_id = pnp
                    .clone()
                    .map(|value| {
                        observed(
                            Sensitive {
                                value,
                                classification: SensitiveDataKind::PnpInstanceId,
                            },
                            "WMI/Win32_VideoController",
                            "PNPDeviceID",
                            &started_at,
                        )
                    })
                    .unwrap_or_else(|| {
                        unavailable(&started_at, "O adaptador não informou PNPDeviceID.")
                    });
                let signed_driver = pnp
                    .as_deref()
                    .map(normalize_pnp_device_id)
                    .and_then(|id| driver_map.get(&id));
                let driver_provider = signed_driver
                    .and_then(|fields| fields.0.clone())
                    .map(|value| {
                        observed(
                            value,
                            "WMI/Win32_PnPSignedDriver",
                            "DriverProviderName",
                            &started_at,
                        )
                    })
                    .or_else(|| {
                        property_string(object, w!("DriverProviderName")).map(|value| {
                            observed(
                                value,
                                "WMI/Win32_VideoController",
                                "DriverProviderName",
                                &started_at,
                            )
                        })
                    })
                    .unwrap_or_else(|| {
                        unavailable(
                            &started_at,
                            "O provedor não foi informado por Win32_PnPSignedDriver nem Win32_VideoController.",
                        )
                    });
                let driver_version = property_string(object, w!("DriverVersion"))
                    .map(|v| observed(v, "WMI/Win32_VideoController", "DriverVersion", &started_at))
                    .unwrap_or_else(|| unavailable(&started_at, "O driver não informou a versão."));
                let driver_date = property_string(object, w!("DriverDate"))
                    .and_then(|v| {
                        let date = v.get(..8)?;
                        (date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()))
                            .then(|| format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..8]))
                    })
                    .map(|v| observed(v, "WMI/Win32_VideoController", "DriverDate", &started_at))
                    .unwrap_or_else(|| {
                        unavailable(
                            &started_at,
                            "A data do driver não foi informada em formato WMI válido.",
                        )
                    });

                let adapter_details = pnp.as_deref().map(inspect_gpu_adapter);
                let adapter_kind = adapter_details
                    .as_ref()
                    .and_then(|details| details.as_ref().ok())
                    .map(|details| {
                        observed(
                            details.kind.clone(),
                            "Win32 D3DKMT",
                            "D3DKMT_ADAPTERTYPE",
                            &started_at,
                        )
                    })
                    .unwrap_or_else(|| {
                        unavailable(
                            &started_at,
                            adapter_details
                                .as_ref()
                                .and_then(|details| details.as_ref().err())
                                .map(String::as_str)
                                .unwrap_or("Não há PNPDeviceID para classificar o adaptador."),
                        )
                    });

                adapters.push(GpuAdapterInfo {
                    name,
                    vendor,
                    device_id,
                    pnp_device_id,
                    driver_status,
                    driver_problem_code,
                    adapter_kind,
                    driver_provider,
                    driver_version,
                    driver_date,
                    dedicated_memory_bytes: adapter_details
                        .as_ref()
                        .and_then(|details| details.as_ref().ok())
                        .map(|details| {
                            observed(
                                details.dedicated_memory_bytes,
                                "DXGI/IDXGIAdapter1",
                                "DXGI_ADAPTER_DESC1.DedicatedVideoMemory",
                                &started_at,
                            )
                        })
                        .unwrap_or_else(|| {
                            unavailable(
                                &started_at,
                                "Memória dedicada indisponível pela enumeração DXGI.",
                            )
                        }),
                    shared_memory_bytes: adapter_details
                        .as_ref()
                        .and_then(|details| details.as_ref().ok())
                        .map(|details| {
                            observed(
                                details.shared_memory_bytes,
                                "DXGI/IDXGIAdapter1",
                                "DXGI_ADAPTER_DESC1.SharedSystemMemory",
                                &started_at,
                            )
                        })
                        .unwrap_or_else(|| {
                            unavailable(
                                &started_at,
                                "Memória compartilhada indisponível pela enumeração DXGI.",
                            )
                        }),
                    is_primary: adapter_details
                        .as_ref()
                        .and_then(|details| details.as_ref().ok())
                        .map(|details| {
                            observed(
                                details.is_primary,
                                "DXGI/IDXGIOutput + GetMonitorInfoW",
                                "MONITORINFOF_PRIMARY",
                                &started_at,
                            )
                        })
                        .unwrap_or_else(|| {
                            unavailable(
                                &started_at,
                                "Adaptador primário indisponível pela enumeração DXGI.",
                            )
                        }),
                    active_outputs: adapter_details
                        .as_ref()
                        .and_then(|details| details.as_ref().ok())
                        .map(|details| {
                            observed(
                                details.active_outputs,
                                "DXGI/IDXGIAdapter1::EnumOutputs",
                                "DXGI_OUTPUT_DESC.AttachedToDesktop",
                                &started_at,
                            )
                        })
                        .unwrap_or_else(|| {
                            unavailable(
                                &started_at,
                                "Saídas ativas indisponíveis pela enumeração DXGI.",
                            )
                        }),
                    // As APIs são testadas contra o objeto DXGI associado aos IDs PCI.
                    graphics_apis: adapter_details
                        .as_ref()
                        .and_then(|details| details.as_ref().ok())
                        .map(|details| details.graphics_apis.clone())
                        .unwrap_or_default(),
                    compute_apis: adapter_details
                        .as_ref()
                        .and_then(|details| details.as_ref().ok())
                        .map(|details| details.compute_apis.clone())
                        .unwrap_or_default(),
                    video_codecs: adapter_details
                        .as_ref()
                        .and_then(|details| details.as_ref().ok())
                        .map(|details| details.video_codecs.clone())
                        .unwrap_or_default(),
                });
            }
            Ok(adapters)
        })();

        if initialized_here {
            unsafe { CoUninitialize() };
        }
        let mut adapters = result?;
        if adapters.is_empty() {
            return Err("WMI não retornou adaptadores em Win32_VideoController.".into());
        }
        let opengl_associated = associate_opengl_with_adapters(&mut adapters, &started_at);
        let data = GpuCategory {
            adapters,
            // Mantido vazio por compatibilidade do contrato. A coleta global
            // de DLLs foi removida porque não comprova suporte de nenhum adaptador.
            graphics_apis: Vec::new(),
        };
        let finished_at = now_utc().unwrap_or_else(|| started_at.clone());
        let collection = CategoryCollection {
            state: InventoryValueState::Available,
            started_at,
            finished_at,
            duration_ms: started.elapsed().as_millis().max(1).min(u64::MAX as u128) as u64,
            data: Some(data),
            issues: Vec::<InventoryIssue>::new(),
            warnings: if opengl_associated {
                Vec::new()
            } else {
                vec!["OpenGL foi consultado por WGL, mas o renderer não pôde ser associado de forma inequívoca a um adaptador; Direct3D 11/12 e Vulkan foram consultados por adaptador.".into()]
            },
        };
        collection.validate()?;
        Ok(collection)
    }

    pub(super) fn collect_firmware_category() -> Result<CategoryCollection<FirmwareCategory>, String>
    {
        let started = Instant::now();
        let started_at = now_utc().ok_or_else(|| {
            "Não foi possível obter o horário UTC para iniciar a coleta de placa-mãe e firmware."
                .to_string()
        })?;

        let table = smbios_table();
        let motherboard_fields =
            smbios_motherboard_string_values(table.as_deref(), &[4, 5, 6, 7], &started_at);
        let bios_fields = smbios_string_values(
            table.as_deref(),
            0,
            &[4, 5, 8],
            &started_at,
            "Tabela SMBIOS indisponível.",
        );

        let mut motherboard_fields = motherboard_fields.into_iter();
        let motherboard_manufacturer = motherboard_fields.next().unwrap();
        let motherboard_product = motherboard_fields.next().unwrap();
        let motherboard_version = motherboard_fields.next().unwrap();
        let motherboard_serial = motherboard_fields
            .next()
            .unwrap()
            .value
            .map(|value| Sensitive {
                value,
                classification: SensitiveDataKind::HardwareSerial,
            });
        let motherboard_serial_number = match motherboard_serial {
            Some(value) => observed(
                value,
                "kernel32!GetSystemFirmwareTable/SMBIOS",
                "Type 2 Serial Number",
                &started_at,
            ),
            None => unavailable(
                &started_at,
                "Número de série da placa-mãe não informado pela estrutura SMBIOS Type 2.",
            ),
        };

        let mut bios_fields = bios_fields.into_iter();
        let bios_vendor = bios_fields.next().unwrap();
        let bios_version = bios_fields.next().unwrap();
        let bios_release_date = bios_fields.next().unwrap();

        let mode = firmware_mode(&started_at);
        let secure_boot = secure_boot_enabled(&started_at, &mode);
        let (tpm, tpm_warning) = collect_tpm(&started_at);

        let mut warnings = Vec::new();
        if table.is_none() {
            warnings.push("A tabela SMBIOS não pôde ser consultada; dados de placa-mãe e BIOS podem ficar indisponíveis.".into());
        }
        if let Some(warning) = tpm_warning {
            warnings.push(warning);
        }

        let data = FirmwareCategory {
            motherboard: MotherboardInfo {
                commercial_brand: unavailable(
                    &started_at,
                    "Marca comercial não identificada por uma fonte local confiável; não inferida do SMBIOS.",
                ),
                smbios_manufacturer: motherboard_manufacturer,
                oem_manufacturer: unavailable(
                    &started_at,
                    "Fabricante industrial/OEM não identificado por uma fonte verificável.",
                ),
                product: motherboard_product,
                version: motherboard_version,
                serial_number: motherboard_serial_number,
            },
            bios: BiosInfo {
                vendor: bios_vendor,
                version: bios_version,
                release_date: bios_release_date,
                mode,
            },
            tpm,
            secure_boot_enabled: secure_boot,
        };

        let finished_at = now_utc().unwrap_or_else(|| started_at.clone());
        let duration_ms = started.elapsed().as_millis().max(1).min(u64::MAX as u128) as u64;
        let collection = CategoryCollection {
            state: InventoryValueState::Available,
            started_at,
            finished_at,
            duration_ms,
            data: Some(data),
            issues: Vec::<InventoryIssue>::new(),
            warnings,
        };
        collection.validate()?;
        Ok(collection)
    }

    fn architecture(at: &str) -> Observed<OsArchitecture> {
        let mut info = std::mem::MaybeUninit::<SystemInfo>::zeroed();
        unsafe { GetNativeSystemInfo(info.as_mut_ptr()) };
        let architecture = unsafe { info.assume_init() }.processor_architecture;
        let value = match architecture {
            0 => OsArchitecture::X86,
            9 => OsArchitecture::X64,
            12 => OsArchitecture::Arm64,
            _ => {
                return unavailable(
                    at,
                    "Arquitetura nativa não reconhecida pela API do Windows.",
                )
            }
        };
        observed(
            value,
            "kernel32!GetNativeSystemInfo",
            "wProcessorArchitecture",
            at,
        )
    }

    fn computer_name(at: &str) -> Observed<String> {
        let mut buffer = vec![0u16; 256];
        let mut size = buffer.len() as u32;
        let ok = unsafe { GetComputerNameExW(5, buffer.as_mut_ptr(), &mut size) };
        if ok == 0 || size == 0 {
            return unavailable(at, "GetComputerNameExW não retornou o nome do dispositivo.");
        }
        let value = String::from_utf16_lossy(&buffer[..size as usize]);
        observed(
            value,
            "kernel32!GetComputerNameExW",
            "ComputerNamePhysicalDnsHostname",
            at,
        )
    }

    fn ui_language(at: &str) -> Observed<String> {
        let language = unsafe { GetUserDefaultUILanguage() };
        let mut buffer = vec![0u16; 85];
        let written = unsafe { LCIDToLocaleName(language as u32, buffer.as_mut_ptr(), 85, 0) };
        if written <= 1 {
            return unavailable(at, "Não foi possível resolver o idioma da interface.");
        }
        let value = String::from_utf16_lossy(&buffer[..written as usize - 1]);
        observed(
            value,
            "kernel32!GetUserDefaultUILanguage",
            "LCIDToLocaleName",
            at,
        )
    }

    fn system_locale(at: &str) -> Observed<String> {
        let mut buffer = vec![0u16; 85];
        let written = unsafe { GetSystemDefaultLocaleName(buffer.as_mut_ptr(), 85) };
        if written <= 1 {
            return unavailable(at, "Não foi possível consultar a localidade do sistema.");
        }
        let value = String::from_utf16_lossy(&buffer[..written as usize - 1]);
        observed(
            value,
            "kernel32!GetSystemDefaultLocaleName",
            "locale_name",
            at,
        )
    }

    fn boot_time(at: &str) -> Observed<String> {
        let mut current = FileTime { low: 0, high: 0 };
        unsafe { GetSystemTimeAsFileTime(&mut current) };
        let current_ticks = ((current.high as u64) << 32) | current.low as u64;
        let uptime_ticks = unsafe { GetTickCount64() }.saturating_mul(10_000);
        let boot_ticks = current_ticks.saturating_sub(uptime_ticks);
        let value = FileTime {
            low: boot_ticks as u32,
            high: (boot_ticks >> 32) as u32,
        };
        file_time_to_iso(value)
            .map(|value| observed(value, "kernel32!GetTickCount64", "system_boot_time", at))
            .unwrap_or_else(|| {
                unavailable(at, "Não foi possível calcular o horário de inicialização.")
            })
    }

    fn install_date(at: &str) -> Observed<String> {
        const WINDOWS_EPOCH_OFFSET_SECONDS: u64 = 11_644_473_600;
        let Some(seconds) = read_registry_dword(
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "InstallDate",
        ) else {
            return unavailable(at, "InstallDate não está disponível no Registro.");
        };
        let ticks = (seconds as u64 + WINDOWS_EPOCH_OFFSET_SECONDS) * 10_000_000;
        let file_time = FileTime {
            low: ticks as u32,
            high: (ticks >> 32) as u32,
        };
        file_time_to_iso(file_time)
            .map(|value| observed(value, "Windows Registry", "InstallDate", at))
            .unwrap_or_else(|| unavailable(at, "InstallDate não pôde ser convertido para UTC."))
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PointL {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct DevModeDisplayFields {
        position: PointL,
        display_orientation: u32,
        display_fixed_output: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    union DevModePosition {
        display: DevModeDisplayFields,
        position: PointL,
        display_orientation: u32,
        display_fixed_output: u32,
    }

    #[repr(C)]
    struct DevModeW {
        device_name: [u16; 32],
        spec_version: u16,
        driver_version: u16,
        size: u16,
        driver_extra: u16,
        fields: u32,
        position: DevModePosition,
        color: i16,
        duplex: i16,
        y_resolution: i16,
        tt_option: i16,
        collate: i16,
        form_name: [u16; 32],
        log_pixels: u16,
        bits_per_pel: u32,
        pels_width: u32,
        pels_height: u32,
        display_flags: u32,
        display_frequency: u32,
        icm_method: u32,
        icm_intent: u32,
        media_type: u32,
        dither_type: u32,
        reserved1: u32,
        reserved2: u32,
        panning_width: u32,
        panning_height: u32,
    }

    #[repr(C)]
    struct DisplayDeviceW {
        cb: u32,
        device_name: [u16; 32],
        device_string: [u16; 128],
        state_flags: u32,
        device_id: [u16; 128],
        device_key: [u16; 128],
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumDisplayDevicesW(
            device: *const u16,
            device_number: u32,
            display_device: *mut DisplayDeviceW,
            flags: u32,
        ) -> i32;
        fn EnumDisplaySettingsExW(
            device_name: *const u16,
            mode_number: u32,
            dev_mode: *mut DevModeW,
            flags: u32,
        ) -> i32;
    }

    fn fixed_wide(value: &[u16]) -> String {
        let end = value
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(value.len());
        String::from_utf16_lossy(&value[..end]).trim().to_string()
    }

    fn current_display_mode(device_name: &str, at: &str) -> Observed<DisplayMode> {
        let mut mode: DevModeW = unsafe { std::mem::zeroed() };
        mode.size = std::mem::size_of::<DevModeW>() as u16;
        let device = wide(device_name);
        let success = unsafe { EnumDisplaySettingsExW(device.as_ptr(), u32::MAX, &mut mode, 0) };
        if success == 0 || mode.pels_width == 0 || mode.pels_height == 0 {
            return unavailable(
                at,
                "O Windows não informou o modo de vídeo atualmente configurado.",
            );
        }

        let refresh_rate_millihz = if mode.display_frequency > 1 {
            mode.display_frequency.saturating_mul(1000)
        } else {
            0
        };
        if refresh_rate_millihz == 0 {
            return unavailable(
                at,
                "O Windows informou a resolução atual, mas não uma frequência válida.",
            );
        }

        observed(
            DisplayMode {
                width_px: mode.pels_width,
                height_px: mode.pels_height,
                refresh_rate_millihz,
                bits_per_color: None,
            },
            "user32!EnumDisplaySettingsExW",
            "ENUM_CURRENT_SETTINGS",
            at,
        )
    }

    fn edid_detailed_timing(edid: &[u8]) -> Option<(DisplayMode, bool)> {
        if edid.len() < 128 || edid[..8] != [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0] {
            return None;
        }

        let preferred_flag = edid[24] & 0x02 != 0;
        for offset in [54usize, 72, 90, 108] {
            let descriptor = edid.get(offset..offset + 18)?;
            let pixel_clock_10khz = u16::from_le_bytes([descriptor[0], descriptor[1]]) as u64;
            if pixel_clock_10khz == 0 {
                continue;
            }

            let horizontal_active = descriptor[2] as u32 | (((descriptor[4] as u32) & 0xf0) << 4);
            let horizontal_blanking = descriptor[3] as u32 | (((descriptor[4] as u32) & 0x0f) << 8);
            let vertical_active = descriptor[5] as u32 | (((descriptor[7] as u32) & 0xf0) << 4);
            let vertical_blanking = descriptor[6] as u32 | (((descriptor[7] as u32) & 0x0f) << 8);
            let horizontal_total = horizontal_active.checked_add(horizontal_blanking)?;
            let vertical_total = vertical_active.checked_add(vertical_blanking)?;
            if horizontal_active == 0
                || vertical_active == 0
                || horizontal_total == 0
                || vertical_total == 0
            {
                continue;
            }

            let pixel_clock_hz = pixel_clock_10khz * 10_000;
            let denominator = horizontal_total as u64 * vertical_total as u64;
            let refresh_rate_millihz =
                ((pixel_clock_hz * 1000 + denominator / 2) / denominator) as u32;
            if refresh_rate_millihz == 0 {
                continue;
            }

            return Some((
                DisplayMode {
                    width_px: horizontal_active,
                    height_px: vertical_active,
                    refresh_rate_millihz,
                    bits_per_color: None,
                },
                preferred_flag,
            ));
        }
        None
    }

    fn native_display_mode(edid: Option<&[u8]>, at: &str) -> Observed<DisplayMode> {
        match edid.and_then(edid_detailed_timing) {
            Some((mode, true)) => observed(
                mode,
                "Windows EDID",
                "preferred_detailed_timing_descriptor",
                at,
            ),
            Some((mode, false)) => identified(
                mode,
                "Windows EDID",
                "first_detailed_timing_descriptor",
                at,
            ),
            None => unavailable(
                at,
                "O EDID não informou um timing detalhado utilizável para identificar a resolução nativa.",
            ),
        }
    }

    fn enumerate_display_devices(device: Option<&str>, index: u32) -> Option<DisplayDeviceW> {
        let mut result: DisplayDeviceW = unsafe { std::mem::zeroed() };
        result.cb = std::mem::size_of::<DisplayDeviceW>() as u32;
        let device = device.map(wide);
        let pointer = device.as_ref().map_or(ptr::null(), |value| value.as_ptr());
        (unsafe { EnumDisplayDevicesW(pointer, index, &mut result, 0) } != 0).then_some(result)
    }

    fn monitor_registry_hardware_id(device_id: &str) -> Option<String> {
        let normalized = device_id.replace('/', r"\");
        let mut parts = normalized.split('\\');
        let prefix = parts.next()?.to_ascii_uppercase();
        if prefix != "MONITOR" && prefix != "DISPLAY" {
            return None;
        }
        let hardware_id = parts.next()?.trim();
        (!hardware_id.is_empty()).then(|| hardware_id.to_string())
    }

    fn read_edid_from_registry_path(registry_path: &str) -> Result<Vec<u8>, u32> {
        let path = wide(registry_path);
        let name = wide("EDID");
        let mut bytes = vec![0u8; 4096];
        let mut size = bytes.len() as u32;
        let mut kind = 0u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                path.as_ptr(),
                name.as_ptr(),
                0x0000_0008,
                &mut kind,
                bytes.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if result != 0 {
            return Err(result as u32);
        }
        if size < 128 || size as usize > bytes.len() {
            return Err(13);
        }
        bytes.truncate(size as usize);
        Ok(bytes)
    }

    fn read_monitor_edid(device_id: &str) -> Result<Vec<u8>, (u32, String)> {
        let hardware_id = monitor_registry_hardware_id(device_id)
            .ok_or_else(|| (87, format!("identificador PnP inválido: {device_id}")))?;
        let enum_path = format!(r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{hardware_id}");
        let enum_path_wide = wide(&enum_path);
        let mut device_key = 0isize;
        let open_result = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                enum_path_wide.as_ptr(),
                0,
                0x0002_0019,
                &mut device_key,
            )
        };
        if open_result != 0 {
            return Err((open_result as u32, enum_path));
        }

        let mut last_error = 2u32;
        let mut last_path = enum_path.clone();
        for index in 0..128 {
            let mut instance_name = vec![0u16; 256];
            let mut name_length = instance_name.len() as u32;
            let enum_result = unsafe {
                RegEnumKeyExW(
                    device_key,
                    index,
                    instance_name.as_mut_ptr(),
                    &mut name_length,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if enum_result != 0 {
                if enum_result == 259 {
                    break;
                }
                last_error = enum_result as u32;
                break;
            }
            let instance = String::from_utf16_lossy(&instance_name[..name_length as usize]);
            let candidate_path = format!(r"{enum_path}\{instance}\Device Parameters");
            match read_edid_from_registry_path(&candidate_path) {
                Ok(bytes) => {
                    unsafe { RegCloseKey(device_key) };
                    return Ok(bytes);
                }
                Err(error) => {
                    last_error = error;
                    last_path = candidate_path;
                }
            }
        }
        unsafe { RegCloseKey(device_key) };
        Err((last_error, last_path))
    }

    fn unavailable_edid<T>(at: &str, note: &str, error: &(u32, String)) -> Observed<T> {
        Observed {
            value: None,
            state: InventoryValueState::Unavailable,
            confidence: InventoryConfidence::Unavailable,
            source: Some(InventorySource {
                provider: format!("advapi32!RegGetValueW HKLM\\\\{}", error.1),
                member: Some("EDID".into()),
                native_code: Some(format!("Win32 {}", error.0)),
            }),
            collected_at: at.into(),
            note: Some(note.into()),
        }
    }

    fn edid_manufacturer(edid: &[u8]) -> Option<String> {
        if edid.len() < 128 || edid[..8] != [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0] {
            return None;
        }
        let code = u16::from_be_bytes([edid[8], edid[9]]);
        let chars = [
            ((code >> 10) & 0x1f) as u8,
            ((code >> 5) & 0x1f) as u8,
            (code & 0x1f) as u8,
        ];
        chars
            .iter()
            .all(|c| (1..=26).contains(c))
            .then(|| chars.iter().map(|c| (b'A' + c - 1) as char).collect())
    }

    fn edid_product_code(edid: &[u8]) -> Option<String> {
        (edid.len() >= 128).then(|| format!("{:04X}", u16::from_le_bytes([edid[10], edid[11]])))
    }

    fn edid_product_name(edid: &[u8]) -> Option<String> {
        if edid.len() < 128 || edid[..8] != [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0] {
            return None;
        }

        for offset in [54usize, 72, 90, 108] {
            let descriptor = edid.get(offset..offset + 18)?;
            if descriptor[..5] != [0, 0, 0, 0xfc, 0] {
                continue;
            }
            let text = descriptor[5..18]
                .iter()
                .take_while(|byte| **byte != 0x0a && **byte != 0x00)
                .map(|byte| *byte as char)
                .collect::<String>()
                .trim()
                .to_string();
            if !text.is_empty()
                && text
                    .chars()
                    .all(|character| character.is_ascii_graphic() || character == ' ')
                && !is_placeholder(&text)
            {
                return Some(text);
            }
        }
        None
    }

    fn is_generic_monitor_name(value: &str) -> bool {
        let normalized = value.trim().to_ascii_lowercase();
        normalized.is_empty()
            || normalized == "generic pnp monitor"
            || normalized == "generic monitor"
            || normalized == "monitor padrão"
            || normalized == "default monitor"
            || normalized == "plug and play monitor"
            || is_placeholder(value)
    }

    // Canonicaliza representações equivalentes do identificador PnP,
    // preservando os componentes da instância para evitar associação ambígua.
    fn normalize_pnp_device_id(value: &str) -> String {
        value
            .trim()
            .trim_start_matches(r"\\?\")
            .replace('#', r"\")
            .replace('/', r"\")
            .to_ascii_uppercase()
    }

    // Extrai o identificador PCI (DEV_xxxx) mesmo quando VEN_ e DEV_ estão
    // no mesmo segmento do identificador PnP.
    fn pci_device_id(value: &str) -> Option<String> {
        normalize_pnp_device_id(value)
            .split(['\\', '&'])
            .find_map(|part| part.strip_prefix("DEV_"))
            .map(|value| value.chars().take(4).collect::<String>())
            .filter(|value| value.len() == 4 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
    }

    fn edid_serial(edid: &[u8]) -> Option<String> {
        if edid.len() < 128 {
            return None;
        }
        let serial = u32::from_le_bytes(edid[12..16].try_into().ok()?);
        (serial != 0 && serial != u32::MAX).then(|| serial.to_string())
    }

    fn monitor_hardware_id(value: &str) -> Option<String> {
        let normalized = normalize_pnp_device_id(value);
        let mut parts = normalized.split('\\');
        let class = parts.next()?;
        let hardware = parts.next()?;
        if !matches!(class, "MONITOR" | "DISPLAY") || hardware.is_empty() {
            return None;
        }
        Some(hardware.to_string())
    }

    type PnpDriverFields = (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );

    fn find_monitor_driver<'a>(
        drivers: &'a std::collections::HashMap<String, PnpDriverFields>,
        device_id: &str,
    ) -> Option<&'a PnpDriverFields> {
        let normalized = normalize_pnp_device_id(device_id);
        if let Some(driver) = drivers.get(&normalized) {
            return Some(driver);
        }

        let hardware_id = monitor_hardware_id(&normalized)?;
        let mut matches = drivers
            .iter()
            .filter(|(id, _)| monitor_hardware_id(id).as_deref() == Some(hardware_id.as_str()));
        let matched = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        Some(matched.1)
    }

    // Lê o código de problema diretamente da entidade PnP. O código 28
    // (CM_PROB_FAILED_INSTALL) é a evidência explícita de driver ausente;
    // falha de associação com Win32_PnPSignedDriver, isoladamente, não basta.
    fn pnp_problem_map() -> std::collections::HashMap<String, Option<u32>> {
        use ::windows::core::{BSTR, PCWSTR};
        use ::windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize,
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
        };
        use ::windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
        use ::windows::Win32::System::Variant::VARIANT;
        use ::windows::Win32::System::Wmi::{
            IEnumWbemClassObject, IWbemClassObject, IWbemLocator, WbemLocator,
            WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
        };

        fn property_string(object: &IWbemClassObject, name: PCWSTR) -> Option<String> {
            let mut value = VARIANT::default();
            unsafe { object.Get(name, 0, &mut value, None, None) }.ok()?;
            let value = BSTR::try_from(&value).ok()?.to_string().trim().to_string();
            (!value.is_empty()).then_some(value)
        }

        fn property_u32(object: &IWbemClassObject, name: PCWSTR) -> Option<u32> {
            let mut value = VARIANT::default();
            unsafe { object.Get(name, 0, &mut value, None, None) }.ok()?;
            u32::try_from(&value).ok()
        }

        std::thread::Builder::new()
            .name("qboa-pnp-problems".into())
            .spawn(|| {
                let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                let initialized_here = init.is_ok();
                if !initialized_here && init.0 != 0x80010106u32 as i32 {
                    return std::collections::HashMap::new();
                }
                let result = (|| {
                    let locator: IWbemLocator =
                        unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER) }
                            .ok()?;
                    let namespace = BSTR::from("ROOT\\CIMV2");
                    let empty = BSTR::new();
                    let services = unsafe {
                        locator.ConnectServer(&namespace, &empty, &empty, &empty, 0, &empty, None)
                    }
                    .ok()?;
                    unsafe {
                        CoSetProxyBlanket(
                            &services,
                            RPC_C_AUTHN_WINNT,
                            RPC_C_AUTHZ_NONE,
                            None,
                            RPC_C_AUTHN_LEVEL_CALL,
                            RPC_C_IMP_LEVEL_IMPERSONATE,
                            None,
                            EOAC_NONE,
                        )
                    }
                    .ok()?;
                    let language = BSTR::from("WQL");
                    let query = BSTR::from(
                        "SELECT PNPDeviceID, ConfigManagerErrorCode FROM Win32_PnPEntity",
                    );
                    let enumerator: IEnumWbemClassObject = unsafe {
                        services.ExecQuery(
                            &language,
                            &query,
                            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                            None,
                        )
                    }
                    .ok()?;
                    let mut map = std::collections::HashMap::new();
                    loop {
                        let mut objects = [None];
                        let mut returned = 0;
                        if unsafe { enumerator.Next(WBEM_INFINITE, &mut objects, &mut returned) }
                            .is_err()
                            || returned == 0
                        {
                            break;
                        }
                        let Some(object) = objects[0].as_ref() else {
                            continue;
                        };
                        let Some(id) = property_string(object, ::windows::core::w!("PNPDeviceID"))
                        else {
                            continue;
                        };
                        let code =
                            property_u32(object, ::windows::core::w!("ConfigManagerErrorCode"));
                        map.insert(normalize_pnp_device_id(&id), code);
                    }
                    Some(map)
                })()
                .unwrap_or_default();
                if initialized_here {
                    unsafe {
                        CoUninitialize();
                    }
                }
                result
            })
            .map(|worker| worker.join().ok())
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn pnp_device_state(code: Option<u32>) -> Option<PnpDeviceState> {
        match code {
            Some(0) => Some(PnpDeviceState::Started),
            Some(22) => Some(PnpDeviceState::Disabled),
            Some(28) => Some(PnpDeviceState::Missing),
            Some(_) => Some(PnpDeviceState::Error),
            None => None,
        }
    }

    fn pnp_driver_map() -> std::collections::HashMap<String, PnpDriverFields> {
        use ::windows::core::{BSTR, PCWSTR};
        use ::windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize,
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
        };
        use ::windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
        use ::windows::Win32::System::Variant::VARIANT;
        use ::windows::Win32::System::Wmi::{
            IEnumWbemClassObject, IWbemClassObject, IWbemLocator, WbemLocator,
            WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
        };

        fn property_string(object: &IWbemClassObject, name: PCWSTR) -> Option<String> {
            let mut value = VARIANT::default();
            unsafe { object.Get(name, 0, &mut value, None, None) }.ok()?;
            let value = BSTR::try_from(&value).ok()?.to_string().trim().to_string();
            (!value.is_empty()
                && !value.eq_ignore_ascii_case("unknown")
                && !value.eq_ignore_ascii_case("not supported"))
            .then_some(value)
        }

        std::thread::Builder::new()
            .name("qboa-monitor-wmi".into())
            .spawn(|| {
        let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let initialized_here = init.is_ok();
        if !initialized_here && init.0 != 0x80010106u32 as i32 {
            return std::collections::HashMap::new();
        }
        let result = (|| {
            let locator: IWbemLocator = unsafe {
                CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)
            }.ok()?;
            let namespace = BSTR::from("ROOT\\CIMV2");
            let empty = BSTR::new();
            let services = unsafe {
                locator.ConnectServer(&namespace, &empty, &empty, &empty, 0, &empty, None)
            }.ok()?;
            unsafe {
                CoSetProxyBlanket(&services, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None,
                    RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)
            }.ok()?;
            let language = BSTR::from("WQL");
            let query = BSTR::from("SELECT DeviceID, DriverProviderName, DriverVersion, DriverDate, InfName FROM Win32_PnPSignedDriver");
            let enumerator: IEnumWbemClassObject = unsafe {
                services.ExecQuery(&language, &query,
                    WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)
            }.ok()?;
            let mut map = std::collections::HashMap::new();
            loop {
                let mut objects = [None];
                let mut returned = 0;
                if unsafe { enumerator.Next(WBEM_INFINITE, &mut objects, &mut returned) }.is_err() || returned == 0 {
                    break;
                }
                let Some(object) = objects[0].as_ref() else { continue };
                let Some(id) = property_string(object, ::windows::core::w!("DeviceID")) else { continue };
                let provider = property_string(object, ::windows::core::w!("DriverProviderName"));
                let version = property_string(object, ::windows::core::w!("DriverVersion"));
                let date = property_string(object, ::windows::core::w!("DriverDate")).and_then(|v| {
                    let d = v.get(..8)?;
                    (d.bytes().all(|b| b.is_ascii_digit())).then(|| format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..8]))
                });
                let inf = property_string(object, ::windows::core::w!("InfName"));
                map.insert(normalize_pnp_device_id(&id), (provider, version, date, inf));
            }
            Some(map)
        })().unwrap_or_default();
        if initialized_here {
            unsafe {
                CoUninitialize();
            }
        }
        result
            })
            .map(|worker| worker.join().ok())
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    unsafe extern "system" fn collect_icm_profile_callback(
        filename: *mut u16,
        parameter: isize,
    ) -> i32 {
        if filename.is_null() || parameter == 0 {
            return 1;
        }
        let mut length = 0usize;
        while length < 32_768 && unsafe { *filename.add(length) } != 0 {
            length += 1;
        }
        if length == 0 || length == 32_768 {
            return 1;
        }
        let value =
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(filename, length) })
                .trim()
                .to_string();
        if !value.is_empty() {
            let profiles = unsafe { &mut *(parameter as *mut Vec<(String, &'static str)>) };
            if !profiles
                .iter()
                .any(|(existing, _)| existing.eq_ignore_ascii_case(&value))
            {
                profiles.push((value, "gdi32!EnumICMProfilesW"));
            }
        }
        1
    }

    fn icm_enumeration_has_no_profiles(result: i32) -> bool {
        // EnumICMProfilesW usa -1 para indicar que não há perfis enumeráveis.
        result == -1
    }

    fn display_color_profile_format(path: &str) -> DisplayColorProfileFormat {
        match path.rsplit_once('.').map(|(_, extension)| extension) {
            Some(extension) if extension.eq_ignore_ascii_case("icc") => {
                DisplayColorProfileFormat::Icc
            }
            Some(extension) if extension.eq_ignore_ascii_case("icm") => {
                DisplayColorProfileFormat::Icm
            }
            _ => DisplayColorProfileFormat::Unknown,
        }
    }

    fn collect_display_color_profiles(device_name: &str, at: &str) -> DisplayColorProfiles {
        let driver = wide("DISPLAY");
        let device = wide(device_name);
        let device_context =
            unsafe { CreateDCW(driver.as_ptr(), device.as_ptr(), ptr::null(), ptr::null()) };
        if device_context == 0 {
            let note = format!(
                "Não foi possível abrir o contexto GDI do monitor para consultar perfis ICC/ICM (dispositivo: {device_name})."
            );
            return DisplayColorProfiles {
                default_profile: unavailable(at, &note),
                profiles: unavailable(at, &note),
                association_scope: unavailable(
                    at,
                    "Escopo efetivo indisponível porque o contexto GDI do monitor não foi aberto.",
                ),
            };
        }

        let mut default_buffer = vec![0u16; 32_768];
        let mut default_size = default_buffer.len() as u32;
        let default_path = (unsafe {
            GetICMProfileW(
                device_context,
                &mut default_size,
                default_buffer.as_mut_ptr(),
            )
        } != 0)
            .then(|| {
                let length = default_buffer
                    .iter()
                    .position(|unit| *unit == 0)
                    .unwrap_or(default_buffer.len());
                String::from_utf16_lossy(&default_buffer[..length])
                    .trim()
                    .to_string()
            })
            .filter(|value| !value.is_empty());

        let mut enumerated_paths: Vec<(String, &'static str)> = Vec::new();
        let enumeration_result = unsafe {
            EnumICMProfilesW(
                device_context,
                Some(collect_icm_profile_callback),
                (&mut enumerated_paths as *mut Vec<(String, &'static str)>) as isize,
            )
        };

        unsafe {
            DeleteDC(device_context);
        }

        let default_profile = default_path
            .as_ref()
            .map(|value| observed(value.clone(), "gdi32!GetICMProfileW", "profile_path", at))
            .unwrap_or_else(|| {
                unavailable(
                    at,
                    "O Windows não informou um perfil ICC/ICM padrão para o contexto deste monitor.",
                )
            });

        if enumeration_result < 0 && !icm_enumeration_has_no_profiles(enumeration_result) {
            return DisplayColorProfiles {
                default_profile,
                profiles: unavailable(
                    at,
                    "EnumICMProfilesW retornou um erro inesperado ao enumerar os perfis associados ao contexto do monitor.",
                ),
                association_scope: identified(
                    DisplayColorProfileScope::EffectiveDeviceContext,
                    "QBoa Digital",
                    "effective_device_context_semantics",
                    at,
                ),
            };
        }

        if enumeration_result == 0 {
            return DisplayColorProfiles {
                default_profile,
                profiles: unavailable(
                    at,
                    "EnumICMProfilesW interrompeu a enumeração antes de concluí-la.",
                ),
                association_scope: identified(
                    DisplayColorProfileScope::EffectiveDeviceContext,
                    "QBoa Digital",
                    "effective_device_context_semantics",
                    at,
                ),
            };
        }

        let profiles = enumerated_paths
            .into_iter()
            .map(|(path, provider)| {
                let is_default = default_path
                    .as_ref()
                    .is_some_and(|default| default.eq_ignore_ascii_case(&path));
                DisplayColorProfile {
                    format: observed(
                        display_color_profile_format(&path),
                        provider,
                        "profile_extension",
                        at,
                    ),
                    path: observed(path, provider, "profile_path", at),
                    is_default: observed(
                        is_default,
                        "gdi32!GetICMProfileW",
                        "default_profile_path_comparison",
                        at,
                    ),
                }
            })
            .collect();

        DisplayColorProfiles {
            default_profile,
            profiles: observed(
                profiles,
                "gdi32!EnumICMProfilesW",
                "associated_profiles",
                at,
            ),
            association_scope: identified(
                DisplayColorProfileScope::EffectiveDeviceContext,
                "QBoa Digital",
                "effective_device_context_semantics",
                at,
            ),
        }
    }

    pub(super) fn collect_display_category() -> Result<CategoryCollection<DisplayCategory>, String>
    {
        let started = Instant::now();
        let at = now_utc().ok_or_else(|| {
            "Não foi possível obter horário UTC para coletar monitores.".to_string()
        })?;
        let mut displays = Vec::new();
        let driver_map = pnp_driver_map();
        let warnings = Vec::new();
        let mut adapter_index = 0;
        while let Some(adapter) = enumerate_display_devices(None, adapter_index) {
            adapter_index += 1;
            if adapter.state_flags & 0x1 == 0 {
                continue;
            }
            let adapter_name = fixed_wide(&adapter.device_name);
            let mut monitor_index = 0;
            while let Some(monitor) = enumerate_display_devices(Some(&adapter_name), monitor_index)
            {
                monitor_index += 1;
                if monitor.state_flags & 0x1 == 0 {
                    continue;
                }
                let device_id = fixed_wide(&monitor.device_id);
                let normalized_device_id = normalize_pnp_device_id(&device_id);
                let driver = find_monitor_driver(&driver_map, &normalized_device_id);
                let driver_provider = driver
                    .and_then(|v| v.0.clone())
                    .map(|v| observed(v, "WMI/Win32_PnPSignedDriver", "DriverProviderName", &at))
                    .unwrap_or_else(|| {
                        unavailable(
                            &at,
                            "Driver PnP do monitor não encontrado ou provedor não informado.",
                        )
                    });
                let driver_version = driver
                    .and_then(|v| v.1.clone())
                    .map(|v| observed(v, "WMI/Win32_PnPSignedDriver", "DriverVersion", &at))
                    .unwrap_or_else(|| {
                        unavailable(&at, "Versão do driver PnP do monitor não informada.")
                    });
                let driver_date = driver
                    .and_then(|v| v.2.clone())
                    .map(|v| observed(v, "WMI/Win32_PnPSignedDriver", "DriverDate", &at))
                    .unwrap_or_else(|| {
                        unavailable(
                            &at,
                            "Data do driver PnP do monitor não informada em formato reconhecido.",
                        )
                    });
                let driver_inf = driver
                    .and_then(|v| v.3.clone())
                    .map(|v| observed(v, "WMI/Win32_PnPSignedDriver", "InfName", &at))
                    .unwrap_or_else(|| {
                        unavailable(&at, "INF do driver PnP do monitor não informado.")
                    });
                let edid_result = read_monitor_edid(&device_id);
                let edid = edid_result.as_ref().ok();
                let manufacturer = edid
                    .and_then(|bytes| edid_manufacturer(bytes))
                    .map(|value| observed(value, "Windows EDID", "manufacturer", &at))
                    .unwrap_or_else(|| match &edid_result {
                        Err(error) => unavailable_edid(
                            &at,
                            "Falha ao consultar o EDID no Registro do Windows.",
                            error,
                        ),
                        Ok(_) => unavailable(&at, "Fabricante não identificado no EDID."),
                    });
                let product = edid
                    .and_then(|bytes| edid_product_code(bytes))
                    .map(|value| observed(value, "Windows EDID", "product_code", &at))
                    .unwrap_or_else(|| match &edid_result {
                        Err(error) => unavailable_edid(
                            &at,
                            "Falha ao consultar o EDID no Registro do Windows.",
                            error,
                        ),
                        Ok(_) => unavailable(&at, "Código de produto não disponível no EDID."),
                    });
                let serial_number = edid
                    .and_then(|bytes| edid_serial(bytes))
                    .map(|value| {
                        observed(
                            Sensitive {
                                value,
                                classification: SensitiveDataKind::HardwareSerial,
                            },
                            "Windows EDID",
                            "serial_number",
                            &at,
                        )
                    })
                    .unwrap_or_else(|| match &edid_result {
                        Err(error) => unavailable_edid(
                            &at,
                            "Falha ao consultar o EDID no Registro do Windows.",
                            error,
                        ),
                        Ok(_) => unavailable(&at, "Número de série não disponível no EDID."),
                    });
                let friendly_name = fixed_wide(&monitor.device_string);
                let commercial_name = edid
                    .and_then(|bytes| edid_product_name(bytes))
                    .map(|value| observed(value, "Windows EDID", "product_name_descriptor_0xFC", &at))
                    .or_else(|| {
                        (!is_generic_monitor_name(&friendly_name)).then(|| {
                            identified(
                                friendly_name.clone(),
                                "user32!EnumDisplayDevicesW",
                                "DeviceString",
                                &at,
                            )
                        })
                    })
                    .unwrap_or_else(|| {
                        unavailable(
                            &at,
                            "Nome comercial não informado no EDID nem pelas APIs de enumeração do Windows.",
                        )
                    });
                displays.push(DisplayInfo {
                    manufacturer,
                    model: product.clone(),
                    commercial_name,
                    friendly_name: if friendly_name.is_empty() {
                        unavailable(&at, "Nome amigável não informado pelo Windows.")
                    } else {
                        observed(
                            friendly_name,
                            "user32!EnumDisplayDevicesW",
                            "DeviceString",
                            &at,
                        )
                    },
                    edid_product_code: product,
                    serial_number,
                    connection_type: unavailable(
                        &at,
                        "O Windows não informou o conector físico (HDMI, D-SUB, DisplayPort etc.).",
                    ),
                    connection_state: observed(
                        DisplayConnectionState::Connected,
                        "user32!EnumDisplayDevicesW",
                        "DISPLAY_DEVICE_ACTIVE",
                        &at,
                    ),
                    is_primary: observed(
                        adapter.state_flags & 0x4 != 0,
                        "user32!EnumDisplayDevicesW",
                        "DISPLAY_DEVICE_PRIMARY_DEVICE",
                        &at,
                    ),
                    current_mode: current_display_mode(&adapter_name, &at),
                    native_mode: native_display_mode(edid.map(|value| value.as_slice()), &at),
                    color_profiles: collect_display_color_profiles(&adapter_name, &at),
                    driver_provider,
                    driver_version,
                    driver_date,
                    driver_inf,
                });
            }
        }
        let state = if displays.is_empty() {
            InventoryValueState::NotDetected
        } else {
            InventoryValueState::Available
        };
        let finished_at = now_utc().unwrap_or_else(|| at.clone());
        let collection = CategoryCollection {
            state,
            started_at: at,
            finished_at,
            duration_ms: started.elapsed().as_millis().max(1).min(u64::MAX as u128) as u64,
            data: Some(DisplayCategory { displays }),
            issues: Vec::new(),
            warnings,
        };
        collection.validate()?;
        Ok(collection)
    }

    pub(super) fn collect() -> Result<(CategoryCollection<SystemCategory>, MachineIdentity), String>
    {
        let started = Instant::now();
        let started_at = now_utc().ok_or_else(|| {
            "Não foi possível obter o horário UTC do Windows para iniciar o inventário.".to_string()
        })?;
        let registry_product_name = registry_string("ProductName", &started_at);
        let os_edition = registry_string("EditionID", &started_at);
        let os_version = os_version(&started_at);
        let display_version = registry_string("DisplayVersion", &started_at);
        let build_text = registry_string("CurrentBuildNumber", &started_at);
        let build_number = match build_text
            .value
            .as_deref()
            .and_then(|v| v.parse::<u32>().ok())
        {
            Some(value) => observed(value, "Windows Registry", "CurrentBuildNumber", &started_at),
            None => unavailable(&started_at, "Build numérico não informado pelo Registro."),
        };
        let os_name = normalize_windows_product_name(
            registry_product_name,
            &os_edition,
            &build_number,
            &started_at,
        );
        let ubr = registry_dword("UBR", &started_at);
        let architecture = architecture(&started_at);
        let ui_language = ui_language(&started_at);
        let system_locale = system_locale(&started_at);
        let install_date = install_date(&started_at);
        let boot_time = boot_time(&started_at);
        let computer_name = computer_name(&started_at);

        let domain_or_workgroup = domain_or_workgroup(&started_at);
        let (manufacturer, model, device_kind, is_virtual_machine) = hardware_identity(&started_at);

        let data = SystemCategory {
            os_name,
            os_edition,
            os_version,
            display_version,
            build_number,
            ubr,
            architecture,
            ui_language,
            system_locale,
            install_date,
            boot_time,
            computer_name: computer_name.clone(),
            domain_or_workgroup,
            device_kind: device_kind.clone(),
        };

        let machine = MachineIdentity {
            computer_name,
            manufacturer,
            model,
            device_kind,
            is_virtual_machine,
        };

        let mut warnings = Vec::new();
        if data.os_name.value.is_none() || data.build_number.value.is_none() {
            warnings.push(
                "Identificação básica do Windows ficou incompleta; alguns valores do Registro não foram lidos."
                    .into(),
            );
        }
        let finished_at = now_utc().unwrap_or_else(|| started_at.clone());
        let duration_ms = started.elapsed().as_millis().max(1).min(u64::MAX as u128) as u64;
        let collection = CategoryCollection {
            state: InventoryValueState::Available,
            started_at,
            finished_at,
            duration_ms,
            data: Some(data),
            issues: Vec::<InventoryIssue>::new(),
            warnings,
        };
        collection.validate()?;
        Ok((collection, machine))
    }

    fn network_wide_string(value: *const u16) -> Option<String> {
        if value.is_null() {
            return None;
        }
        let mut length = 0usize;
        unsafe {
            while *value.add(length) != 0 && length < 32_768 {
                length += 1;
            }
            if length == 0 || length >= 32_768 {
                return None;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(value, length));
            let text = text.trim().to_string();
            (!text.is_empty()).then_some(text)
        }
    }

    fn network_sockaddr_to_ip(address: *mut NetworkSockAddr) -> Option<std::net::IpAddr> {
        if address.is_null() {
            return None;
        }
        let family = unsafe { (*address).family };
        match family {
            2 => {
                let sockaddr = unsafe { &*address.cast::<NetworkSockAddrIn>() };
                Some(std::net::IpAddr::V4(std::net::Ipv4Addr::from(
                    sockaddr.address.to_ne_bytes(),
                )))
            }
            23 => {
                let sockaddr = unsafe { &*address.cast::<NetworkSockAddrIn6>() };
                Some(std::net::IpAddr::V6(std::net::Ipv6Addr::from(
                    sockaddr.address,
                )))
            }
            _ => None,
        }
    }

    fn network_interface_kind(if_type: u32) -> &'static str {
        match if_type {
            6 => "Ethernet",
            71 => "Wi-Fi",
            24 => "Loopback",
            131 => "Túnel",
            243 | 244 => "Rede móvel",
            23 => "PPP",
            37 => "ATM",
            _ => "Outro",
        }
    }

    fn network_virtual_adapter(description: Option<&str>, friendly_name: Option<&str>) -> bool {
        let markers = [
            "virtual",
            "hyper-v",
            "vmware",
            "virtualbox",
            "vethernet",
            "tap-windows",
            "wireguard",
            "vpn",
            "host-only",
            "loopback",
            "tunnel",
        ];
        [description, friendly_name]
            .into_iter()
            .flatten()
            .map(str::to_ascii_lowercase)
            .any(|value| markers.iter().any(|marker| value.contains(marker)))
    }

    fn network_legacy_ipv6_dns(address: &std::net::IpAddr) -> bool {
        match address {
            std::net::IpAddr::V6(value) => value.segments()[0] & 0xffc0 == 0xfec0,
            std::net::IpAddr::V4(_) => false,
        }
    }

    fn network_link_state(status: u32) -> NetworkLinkState {
        match status {
            1 => NetworkLinkState::Up,
            2 => NetworkLinkState::Down,
            5 => NetworkLinkState::Dormant,
            6 => NetworkLinkState::NotPresent,
            _ => NetworkLinkState::Unknown,
        }
    }

    fn network_ip_configurations(
        mut current: *mut NetworkUnicastAddress,
        family: u16,
    ) -> Vec<IpConfiguration> {
        let mut values = Vec::new();
        while !current.is_null() {
            let entry = unsafe { &*current };
            if let Some(address) = network_sockaddr_to_ip(entry.address.sockaddr) {
                let matches_family = matches!(
                    (family, address),
                    (2, std::net::IpAddr::V4(_)) | (23, std::net::IpAddr::V6(_))
                );
                if matches_family {
                    values.push(IpConfiguration {
                        address,
                        prefix_length: entry.on_link_prefix_length,
                        is_temporary: None,
                    });
                }
            }
            current = entry.next;
        }
        values
    }

    fn network_address_list(mut current: *mut NetworkAddressNode) -> Vec<std::net::IpAddr> {
        let mut values = Vec::new();
        while !current.is_null() {
            let entry = unsafe { &*current };
            if let Some(address) = network_sockaddr_to_ip(entry.address.sockaddr) {
                if !values.contains(&address) {
                    values.push(address);
                }
            }
            current = entry.next;
        }
        values
    }

    fn collect_network_adapters() -> Result<Vec<NetworkAdapterInfo>, String> {
        const AF_UNSPEC: u32 = 0;
        const GAA_FLAG_INCLUDE_PREFIX: u32 = 0x0010;
        const GAA_FLAG_INCLUDE_GATEWAYS: u32 = 0x0080;
        const ERROR_BUFFER_OVERFLOW: u32 = 111;
        const ERROR_NO_DATA: u32 = 232;
        const IP_ADAPTER_DHCP_ENABLED: u32 = 0x0004;

        let flags = GAA_FLAG_INCLUDE_PREFIX | GAA_FLAG_INCLUDE_GATEWAYS;
        let mut size = 15_000u32;
        let mut buffer = Vec::<usize>::new();
        let mut collected = false;

        for _ in 0..4 {
            let words = (size as usize).div_ceil(std::mem::size_of::<usize>());
            buffer.resize(words, 0);
            let result = unsafe {
                GetAdaptersAddresses(
                    AF_UNSPEC,
                    flags,
                    ptr::null_mut(),
                    buffer.as_mut_ptr().cast(),
                    &mut size,
                )
            };
            if result == 0 {
                collected = true;
                break;
            }
            if result == ERROR_NO_DATA {
                return Ok(Vec::new());
            }
            if result != ERROR_BUFFER_OVERFLOW {
                return Err(format!(
                    "GetAdaptersAddresses falhou com código Win32 {result}."
                ));
            }
            if size as usize <= buffer.len() * std::mem::size_of::<usize>() {
                size = (buffer.len() * std::mem::size_of::<usize>() * 2) as u32;
            }
        }

        if !collected {
            return Err(
                "GetAdaptersAddresses continuou solicitando buffers maiores após quatro tentativas."
                    .into(),
            );
        }

        let at = now_utc().ok_or_else(|| {
            "Não foi possível obter horário UTC para registrar a coleta de rede.".to_string()
        })?;
        let mut adapters = Vec::new();
        let mut current = buffer.as_mut_ptr().cast::<NetworkAdapterAddresses>();

        while !current.is_null() {
            let adapter = unsafe { &*current };
            let name = network_wide_string(adapter.friendly_name);
            let description = network_wide_string(adapter.description);
            let if_type = adapter.if_type;
            let kind = network_interface_kind(if_type);
            let virtual_adapter = network_virtual_adapter(description.as_deref(), name.as_deref());
            let is_physical = if matches!(if_type, 24 | 131) || virtual_adapter {
                identified(
                    false,
                    "iphlpapi!GetAdaptersAddresses",
                    "Description/FriendlyName",
                    &at,
                )
            } else {
                unavailable(
                    &at,
                    "A API IP Helper não confirma a natureza física do adaptador; é necessária associação PnP.",
                )
            };
            let status = observed(
                network_link_state(adapter.oper_status),
                "iphlpapi!GetAdaptersAddresses",
                "OperStatus",
                &at,
            );
            let link_speed = if matches!(if_type, 24 | 131) || virtual_adapter {
                None
            } else {
                match (adapter.transmit_link_speed, adapter.receive_link_speed) {
                    (0, 0) => None,
                    (0, receive) => Some(receive),
                    (transmit, 0) => Some(transmit),
                    (transmit, receive) => Some(transmit.min(receive)),
                }
            };
            let link_speed_bps = link_speed
                .map(|value| {
                    observed(
                        value,
                        "iphlpapi!GetAdaptersAddresses",
                        "TransmitLinkSpeed/ReceiveLinkSpeed",
                        &at,
                    )
                })
                .unwrap_or_else(|| {
                    unavailable(
                        &at,
                        "Velocidade física não aplicável ou não informada para esta interface.",
                    )
                });
            let mac_address = if adapter.physical_address_length > 0 {
                let length =
                    (adapter.physical_address_length as usize).min(adapter.physical_address.len());
                let value = adapter.physical_address[..length]
                    .iter()
                    .map(|byte| format!("{byte:02X}"))
                    .collect::<Vec<_>>()
                    .join("-");
                observed(
                    Sensitive {
                        value,
                        classification: SensitiveDataKind::NetworkMac,
                    },
                    "iphlpapi!GetAdaptersAddresses",
                    "PhysicalAddress",
                    &at,
                )
            } else {
                unavailable(&at, "Endereço MAC não informado para esta interface.")
            };
            let dhcp_enabled = observed(
                adapter.flags & IP_ADAPTER_DHCP_ENABLED != 0,
                "iphlpapi!GetAdaptersAddresses",
                "Flags.DHCP_ENABLED",
                &at,
            );
            let ipv4_interface_metric = observed(
                adapter.ipv4_metric,
                "iphlpapi!GetAdaptersAddresses",
                "Ipv4Metric",
                &at,
            );
            let ipv6_interface_metric = observed(
                adapter.ipv6_metric,
                "iphlpapi!GetAdaptersAddresses",
                "Ipv6Metric",
                &at,
            );
            let ipv4 = network_ip_configurations(adapter.first_unicast_address, 2);
            let ipv6 = network_ip_configurations(adapter.first_unicast_address, 23);
            let gateways = network_address_list(adapter.first_gateway_address);
            let dns_servers = network_address_list(adapter.first_dns_server_address)
                .into_iter()
                .filter(|address| !network_legacy_ipv6_dns(address))
                .collect();

            adapters.push(NetworkAdapterInfo {
                name: name
                    .map(|value| observed(value, "iphlpapi!GetAdaptersAddresses", "FriendlyName", &at))
                    .unwrap_or_else(|| unavailable(&at, "Nome amigável não informado pelo Windows.")),
                description: description
                    .map(|value| observed(value, "iphlpapi!GetAdaptersAddresses", "Description", &at))
                    .unwrap_or_else(|| unavailable(&at, "Descrição do adaptador não informada pelo Windows.")),
                manufacturer: unavailable(
                    &at,
                    "O fabricante não é exposto pela API IP Helper; requer associação PnP independente.",
                ),
                interface_kind: observed(
                    kind.to_string(),
                    "iphlpapi!GetAdaptersAddresses",
                    "IfType",
                    &at,
                ),
                is_physical,
                status,
                link_speed_bps,
                mac_address,
                driver_provider: unavailable(
                    &at,
                    "O provedor do driver não é exposto pela API IP Helper.",
                ),
                driver_version: unavailable(
                    &at,
                    "A versão do driver não é exposta pela API IP Helper.",
                ),
                dhcp_enabled,
                ipv4,
                ipv6,
                gateways,
                dns_servers,
                ipv4_interface_metric,
                ipv6_interface_metric,
            });

            current = adapter.next;
        }

        Ok(adapters)
    }

    pub(super) fn collect_network_category() -> Result<CategoryCollection<NetworkCategory>, String>
    {
        let started = Instant::now();
        let started_at = now_utc().ok_or_else(|| {
            "Não foi possível obter horário UTC para iniciar a coleta de rede.".to_string()
        })?;
        let adapters = collect_network_adapters()?;
        let finished_at = now_utc().ok_or_else(|| {
            "Não foi possível obter horário UTC para finalizar a coleta de rede.".to_string()
        })?;
        let state = if adapters.is_empty() {
            InventoryValueState::NotDetected
        } else {
            InventoryValueState::Available
        };
        let collection = CategoryCollection {
            state,
            started_at,
            finished_at,
            duration_ms: started.elapsed().as_millis() as u64,
            data: (!adapters.is_empty()).then_some(NetworkCategory { adapters }),
            issues: Vec::new(),
            warnings: Vec::new(),
        };
        collection.validate()?;
        Ok(collection)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn serializes_dxgi_luid_in_windows_byte_order() {
            assert_eq!(
                dxgi_luid_bytes(0x12345678, 0x10203040),
                [0x78, 0x56, 0x34, 0x12, 0x40, 0x30, 0x20, 0x10]
            );
        }

        #[test]
        fn compute_capability_matching_uses_the_complete_luid() {
            let expected = [1, 2, 3, 4, 5, 6, 7, 8];
            assert!(compute_luid_matches(&expected, &expected));
            assert!(!compute_luid_matches(&expected, &[1, 2, 3, 4, 5, 6, 7, 9]));
        }

        #[test]
        fn decodes_cuda_driver_api_version_components() {
            assert_eq!(cuda_driver_api_version(12080).as_deref(), Some("12.8"));
            assert_eq!(cuda_driver_api_version(11040).as_deref(), Some("11.4"));
            assert_eq!(cuda_driver_api_version(0), None);
            assert_eq!(cuda_driver_api_version(-1), None);
        }

        #[test]
        fn decodes_vulkan_api_version_components() {
            assert_eq!(vulkan_api_version((1 << 22) | (3 << 12) | 280), "1.3.280");
        }

        #[test]
        fn matches_opengl_renderer_to_adapter_without_guessing_vendor_only() {
            assert!(graphics_renderer_matches(
                "AMD Radeon(TM) Graphics",
                "AMD Radeon(TM) Graphics"
            ));
            assert!(graphics_renderer_matches(
                "Intel(R) UHD Graphics 630",
                "Intel UHD Graphics 630"
            ));
            assert!(!graphics_renderer_matches(
                "AMD Radeon(TM) Graphics",
                "NVIDIA GeForce RTX 3050"
            ));
            assert!(!graphics_renderer_matches("AMD", "AMD"));
        }

        #[test]
        fn classifies_gpu_adapter_from_d3dkmt_type_flags() {
            assert_eq!(
                gpu_adapter_kind_from_d3dkmt_flags(1 << 2),
                GpuAdapterKind::Virtual
            );
            assert_eq!(
                gpu_adapter_kind_from_d3dkmt_flags(1 << 5),
                GpuAdapterKind::Integrated
            );
            assert_eq!(
                gpu_adapter_kind_from_d3dkmt_flags(1 << 4),
                GpuAdapterKind::Dedicated
            );
            assert_eq!(
                gpu_adapter_kind_from_d3dkmt_flags(0),
                GpuAdapterKind::Unknown
            );
        }

        #[test]
        fn extracts_pci_device_id_when_vendor_and_device_share_segment() {
            assert_eq!(
                pci_device_id(r"PCI\VEN_1002&DEV_1638&SUBSYS_16361002&REV_C9\4&12C9051D&0&0041"),
                Some("1638".to_string())
            );
            assert_eq!(
                pci_device_id(r"PCI\VEN_10DE&DEV_2684&SUBSYS_00000000\4&123"),
                Some("2684".to_string())
            );
            assert_eq!(pci_device_id(r"USB\VID_1234&PID_5678\ABC"), None);
        }

        #[test]
        fn normalizes_windows_11_iot_enterprise_ltsc_2024_legacy_product_name() {
            let at = "2026-12-03T20:34:42Z";
            let raw = observed(
                "Windows 10 IoT Enterprise LTSC 2024".to_string(),
                "Windows Registry",
                "ProductName",
                at,
            );
            let edition = observed(
                "IoTEnterpriseS".to_string(),
                "Windows Registry",
                "EditionID",
                at,
            );
            let build = observed(26100u32, "Windows Registry", "CurrentBuildNumber", at);

            let normalized = normalize_windows_product_name(raw, &edition, &build, at);

            assert_eq!(
                normalized.value.as_deref(),
                Some("Windows 11 IoT Enterprise LTSC 2024")
            );
            assert_eq!(
                normalized
                    .source
                    .as_ref()
                    .map(|source| source.provider.as_str()),
                Some("Windows identity normalization")
            );
        }

        #[test]
        fn preserves_registry_product_name_when_identity_does_not_match_known_mapping() {
            let at = "2026-12-03T20:34:42Z";
            let raw = observed(
                "Windows 10 Pro".to_string(),
                "Windows Registry",
                "ProductName",
                at,
            );
            let edition = observed(
                "Professional".to_string(),
                "Windows Registry",
                "EditionID",
                at,
            );
            let build = observed(19045u32, "Windows Registry", "CurrentBuildNumber", at);

            let normalized = normalize_windows_product_name(raw, &edition, &build, at);

            assert_eq!(normalized.value.as_deref(), Some("Windows 10 Pro"));
            assert_eq!(
                normalized
                    .source
                    .as_ref()
                    .map(|source| source.provider.as_str()),
                Some("Windows Registry")
            );
        }

        #[test]
        fn smbios_memory_type_uses_raw_type17_values() {
            assert_eq!(smbios_memory_type(18), MemoryTechnology::Ddr);
            assert_eq!(smbios_memory_type(19), MemoryTechnology::Ddr2);
            assert_eq!(smbios_memory_type(20), MemoryTechnology::Ddr2);
            assert_eq!(smbios_memory_type(24), MemoryTechnology::Ddr3);
            assert_eq!(smbios_memory_type(26), MemoryTechnology::Ddr4);
            assert_eq!(smbios_memory_type(29), MemoryTechnology::Lpddr3);
            assert_eq!(smbios_memory_type(30), MemoryTechnology::Lpddr4);
            assert_eq!(smbios_memory_type(34), MemoryTechnology::Ddr5);
            assert_eq!(smbios_memory_type(35), MemoryTechnology::Lpddr5);
            assert_eq!(smbios_memory_type(36), MemoryTechnology::Unknown);
        }

        #[test]
        fn smbios_memory_capacity_decodes_megabytes_and_kilobytes() {
            let mut record = vec![0u8; 0x20];
            record[0x0c..0x0e].copy_from_slice(&4096u16.to_le_bytes());
            assert_eq!(
                smbios_memory_capacity(&record),
                Some(4 * 1024 * 1024 * 1024)
            );
            record[0x0c..0x0e].copy_from_slice(&(0x8000u16 | 1024).to_le_bytes());
            assert_eq!(smbios_memory_capacity(&record), Some(1024 * 1024));
        }

        #[test]
        fn smbios_memory_capacity_uses_extended_size_when_required() {
            let mut record = vec![0u8; 0x20];
            record[0x0c..0x0e].copy_from_slice(&0x7fffu16.to_le_bytes());
            record[0x1c..0x20].copy_from_slice(&32768u32.to_le_bytes());
            assert_eq!(
                smbios_memory_capacity(&record),
                Some(32 * 1024 * 1024 * 1024)
            );
        }

        #[test]
        fn smbios_memory_capacity_does_not_invent_empty_or_unknown_sizes() {
            let mut record = vec![0u8; 0x20];
            assert_eq!(smbios_memory_capacity(&record), None);
            record[0x0c..0x0e].copy_from_slice(&0xffffu16.to_le_bytes());
            assert_eq!(smbios_memory_capacity(&record), None);
        }

        #[test]
        fn smbios_memory_speed_prefers_reported_configured_speed() {
            let mut record = vec![0u8; 0x5c];
            record[0x20..0x22].copy_from_slice(&3200u16.to_le_bytes());
            record[0x58..0x5c].copy_from_slice(&6400u32.to_le_bytes());
            assert_eq!(smbios_memory_speed(&record, 0x20, 0x58), Some(3200));
            record[0x20..0x22].copy_from_slice(&0xffffu16.to_le_bytes());
            assert_eq!(smbios_memory_speed(&record, 0x20, 0x58), Some(6400));
        }

        #[test]
        fn smbios_memory_module_is_preserved_when_capacity_is_unknown() {
            let mut record = vec![0u8; 0x20];
            record[0x0c..0x0e].copy_from_slice(&0xffffu16.to_le_bytes());
            record[0x10] = 1;
            let strings = vec!["DIMM_B1".into()];

            let module = collect_memory_module(&record, &strings, "2026-12-01T12:00:00Z").unwrap();
            assert_eq!(module.locator.value.as_deref(), Some("DIMM_B1"));
            assert_eq!(
                module.capacity_bytes.state,
                InventoryValueState::Unavailable
            );
        }
        #[test]
        fn smbios_memory_module_keeps_cas_and_xmp_unavailable() {
            let mut record = vec![0u8; 0x2a];
            record[0x0c..0x0e].copy_from_slice(&8192u16.to_le_bytes());
            record[0x0e] = 8;
            record[0x10] = 1;
            record[0x11] = 2;
            record[0x12] = 26;
            record[0x15..0x17].copy_from_slice(&3200u16.to_le_bytes());
            record[0x17] = 3;
            record[0x1a] = 4;
            record[0x20..0x22].copy_from_slice(&3200u16.to_le_bytes());
            record[0x26..0x28].copy_from_slice(&1200u16.to_le_bytes());
            let strings = vec![
                "DIMM_A1".into(),
                "BANK 0".into(),
                "Kingston".into(),
                "KF432C16".into(),
            ];

            let module = collect_memory_module(&record, &strings, "2026-12-01T12:00:00Z").unwrap();
            assert_eq!(module.capacity_bytes.value, Some(8 * 1024 * 1024 * 1024));
            assert_eq!(module.memory_type.value, Some(MemoryTechnology::Ddr4));
            assert_eq!(module.configured_speed_mhz.value, Some(3200));
            assert_eq!(module.configured_voltage_mv.value, Some(1200));
            assert_eq!(module.cas_latency.state, InventoryValueState::Unavailable);
            assert_eq!(
                module.xmp_expo_max_speed_mhz.state,
                InventoryValueState::Unavailable
            );
            module.validate().unwrap();
        }

        #[test]
        fn cpuid_cache_sizes_sum_cache_instances_across_logical_processors() {
            // L1D: 32 KiB/core; L1I: 32 KiB/core; L2: 512 KiB/core; L3: 16 MiB/package.
            let entries = [
                ((1 << 5) | (1 << 14) | 1, (31) | (0 << 12) | (7 << 22), 127),
                ((1 << 5) | (1 << 14) | 2, (31) | (0 << 12) | (7 << 22), 127),
                ((2 << 5) | (1 << 14) | 3, (63) | (0 << 12) | (7 << 22), 1023),
                (
                    (3 << 5) | (12 << 14) | 3,
                    (63) | (0 << 12) | (15 << 22),
                    16383,
                ),
            ];
            let caches = cache_sizes_from_cpuid(&entries, Some(12));

            assert_eq!(caches.l1_bytes, Some(6 * 64 * 1024));
            assert_eq!(caches.l2_bytes, Some(6 * 512 * 1024));
            assert_eq!(caches.l3_bytes, Some(16 * 1024 * 1024));
        }

        #[test]
        fn cpuid_cache_sizes_stop_at_invalid_cache_type() {
            let entries = [
                ((1 << 5) | (1 << 14) | 1, 31 | (15 << 22), 63),
                (0, 0, 0),
                ((3 << 5) | (1 << 14) | 3, 63 | (15 << 22), 16383),
            ];
            let caches = cache_sizes_from_cpuid(&entries, Some(2));

            assert_eq!(caches.l1_bytes, Some(32 * 1024));
            assert_eq!(caches.l2_bytes, None);
            assert_eq!(caches.l3_bytes, None);
        }

        #[test]
        fn placeholder_values_are_not_reported_as_real_hardware() {
            assert!(is_placeholder("To Be Filled By O.E.M."));
            assert!(is_placeholder("System Product Name"));
            assert!(!is_placeholder("ASUSTeK COMPUTER INC."));
        }

        #[test]
        fn smbios_parser_resolves_indexed_strings() {
            let table = [
                1, 6, 0, 0, 1, 2, b'A', b'C', b'M', b'E', 0, b'M', b'o', b'd', b'e', b'l', b' ',
                b'X', 0, 0, 127, 4, 0, 0, 0, 0,
            ];
            assert_eq!(
                smbios_strings(&table, 1, &[4, 5]).unwrap(),
                vec!["ACME".to_string(), "Model X".to_string()]
            );
        }

        fn append_smbios_test_structure(
            table: &mut Vec<u8>,
            structure_type: u8,
            formatted_fields: &[u8],
            strings: &[&[u8]],
        ) {
            table.push(structure_type);
            table.push((4 + formatted_fields.len()) as u8);
            table.extend_from_slice(&[0, 0]);
            table.extend_from_slice(formatted_fields);
            if strings.is_empty() {
                table.extend_from_slice(&[0, 0]);
            } else {
                for value in strings {
                    table.extend_from_slice(value);
                    table.push(0);
                }
                table.push(0);
            }
        }

        fn motherboard_test_fields(board_type: u8, indexes: [u8; 4]) -> Vec<u8> {
            let mut fields = vec![0; 10];
            fields[..4].copy_from_slice(&indexes);
            fields[9] = board_type;
            fields
        }

        #[test]
        fn smbios_type_2_selects_motherboard_among_multiple_baseboards() {
            let mut table = Vec::new();
            append_smbios_test_structure(
                &mut table,
                2,
                &motherboard_test_fields(0x0B, [1, 2, 3, 4]),
                &[b"ACME", b"Expansion Board", b"1.0", b"EXP-001"],
            );
            append_smbios_test_structure(
                &mut table,
                2,
                &motherboard_test_fields(0x0A, [1, 2, 3, 4]),
                &[b"PICHAU", b"PCH-B550M-CR", b"1.0", b"MB-123"],
            );
            append_smbios_test_structure(&mut table, 127, &[], &[]);

            assert_eq!(
                smbios_motherboard_strings(&table, &[4, 5, 6, 7]).unwrap(),
                vec![
                    "PICHAU".to_string(),
                    "PCH-B550M-CR".to_string(),
                    "1.0".to_string(),
                    "MB-123".to_string()
                ]
            );
        }

        #[test]
        fn smbios_type_2_does_not_assume_first_structure_is_motherboard() {
            let mut table = Vec::new();
            append_smbios_test_structure(
                &mut table,
                2,
                &motherboard_test_fields(0x0B, [1, 2, 3, 4]),
                &[b"Vendor", b"Other Board", b"1", b"OTHER"],
            );
            append_smbios_test_structure(&mut table, 127, &[], &[]);

            assert!(smbios_motherboard_strings(&table, &[4, 5, 6, 7]).is_none());
        }

        #[test]
        fn smbios_rejects_formatted_length_smaller_than_header() {
            assert!(smbios_find_structure(&[2, 3, 0, 0], |_, _| true).is_none());
        }

        #[test]
        fn smbios_rejects_truncated_formatted_structure() {
            assert!(smbios_find_structure(&[2, 14, 0, 0, 1, 2, 3, 4], |_, _| true).is_none());
        }

        #[test]
        fn smbios_rejects_missing_string_set_terminator() {
            assert!(smbios_find_structure(&[1, 4, 0, 0, b'A', 0], |_, _| true).is_none());
        }

        #[test]
        fn smbios_rejects_invalid_string_index() {
            let mut table = Vec::new();
            append_smbios_test_structure(
                &mut table,
                2,
                &motherboard_test_fields(0x0A, [1, 9, 0, 0]),
                &[b"Vendor"],
            );
            append_smbios_test_structure(&mut table, 127, &[], &[]);

            assert!(smbios_motherboard_strings(&table, &[4, 5, 6, 7]).is_none());
        }

        #[test]
        fn smbios_rejects_string_index_outside_formatted_area() {
            let mut table = Vec::new();
            append_smbios_test_structure(&mut table, 2, &[1, 2], &[b"Vendor"]);
            append_smbios_test_structure(&mut table, 127, &[], &[]);

            assert!(smbios_strings(&table, 2, &[7]).is_none());
        }

        #[test]
        fn smbios_preserves_valid_match_when_later_structure_is_malformed() {
            let mut table = Vec::new();
            append_smbios_test_structure(
                &mut table,
                2,
                &motherboard_test_fields(0x0A, [1, 2, 3, 4]),
                &[b"ACME", b"Board", b"1", b"SN"],
            );
            // Estrutura OEM posterior inválida: não deve apagar o resultado já validado.
            table.extend_from_slice(&[1, 2, 0, 0]);

            assert_eq!(
                smbios_motherboard_strings(&table, &[4, 5, 6, 7]).unwrap(),
                vec![
                    "ACME".to_string(),
                    "Board".to_string(),
                    "1".to_string(),
                    "SN".to_string()
                ]
            );
        }

        #[test]
        fn smbios_rejects_malformed_structure_before_requested_type() {
            let mut table = vec![1, 2, 0, 0];
            append_smbios_test_structure(
                &mut table,
                2,
                &motherboard_test_fields(0x0A, [1, 2, 3, 4]),
                &[b"ACME", b"Board", b"1", b"SN"],
            );

            assert!(smbios_motherboard_strings(&table, &[4, 5, 6, 7]).is_none());
        }

        #[test]
        fn smbios_type_0_resolves_bios_fields() {
            let table = [
                0, 9, 0, 0, 1, 2, 0, 0, 3, b'A', b'M', b'I', 0, b'F', b'1', b'.', b'2', 0, b'1',
                b'1', b'/', b'1', b'7', b'/', b'2', b'0', b'2', b'6', 0, 0, 127, 4, 0, 0, 0, 0,
            ];
            assert_eq!(
                smbios_strings(&table, 0, &[4, 5, 8]).unwrap(),
                vec![
                    "AMI".to_string(),
                    "F1.2".to_string(),
                    "11/17/2026".to_string()
                ]
            );
        }

        #[test]
        fn smbios_chassis_type_is_read_from_the_formatted_structure() {
            let table = [
                3, 6, 0, 0, 1, 3, b'A', b'C', b'M', b'E', 0, 0, 127, 4, 0, 0, 0, 0,
            ];
            assert_eq!(smbios_byte_field(&table, 3, 5), Some(3));
        }

        #[test]
        fn edid_detailed_timing_decodes_preferred_resolution_and_refresh_rate() {
            let mut edid = vec![0u8; 128];
            edid[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
            edid[24] = 0x02;
            let descriptor = &mut edid[54..72];
            descriptor[0..2].copy_from_slice(&14850u16.to_le_bytes());
            descriptor[2] = 0x80;
            descriptor[3] = 0x18;
            descriptor[4] = 0x71;
            descriptor[5] = 0x38;
            descriptor[6] = 0x2d;
            descriptor[7] = 0x40;

            let (mode, preferred) = edid_detailed_timing(&edid).unwrap();
            assert!(preferred);
            assert_eq!(mode.width_px, 1920);
            assert_eq!(mode.height_px, 1080);
            assert_eq!(mode.refresh_rate_millihz, 60_000);
        }

        #[test]
        fn edid_detailed_timing_without_preferred_flag_is_not_confirmed() {
            let mut edid = vec![0u8; 128];
            edid[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
            let descriptor = &mut edid[54..72];
            descriptor[0..2].copy_from_slice(&14850u16.to_le_bytes());
            descriptor[2] = 0x80;
            descriptor[3] = 0x18;
            descriptor[4] = 0x71;
            descriptor[5] = 0x38;
            descriptor[6] = 0x2d;
            descriptor[7] = 0x40;

            let (mode, preferred) = edid_detailed_timing(&edid).unwrap();
            assert!(!preferred);
            assert_eq!(mode.width_px, 1920);
            assert_eq!(mode.height_px, 1080);
            assert_eq!(mode.refresh_rate_millihz, 60_000);
        }

        #[test]
        fn edid_product_name_reads_monitor_name_descriptor() {
            let mut edid = vec![0u8; 128];
            edid[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
            edid[54..59].copy_from_slice(&[0, 0, 0, 0xfc, 0]);
            edid[59..72].copy_from_slice(b"LG M227WAP   ");
            assert_eq!(edid_product_name(&edid).as_deref(), Some("LG M227WAP"));
        }

        #[test]
        fn edid_product_name_ignores_empty_and_placeholder_descriptors() {
            let mut edid = vec![0u8; 128];
            edid[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
            edid[54..59].copy_from_slice(&[0, 0, 0, 0xfc, 0]);
            edid[59..72].copy_from_slice(b"             ");
            assert_eq!(edid_product_name(&edid), None);
            edid[59..72].copy_from_slice(b"Unknown      ");
            assert_eq!(edid_product_name(&edid), None);
        }

        #[test]
        fn monitor_driver_association_matches_display_and_monitor_hardware_ids() {
            let mut drivers = std::collections::HashMap::new();
            drivers.insert(
                r"DISPLAY\GSM579C\5&F4189D0&0&UID264".to_string(),
                (
                    Some("Microsoft".to_string()),
                    Some("10.0.26100.9818".to_string()),
                    Some("2006-06-21".to_string()),
                    Some("monitor.inf".to_string()),
                ),
            );

            let driver = find_monitor_driver(
                &drivers,
                r"MONITOR\GSM579C\{4D36E96E-E325-11CE-BFC1-08002BE10318}\0000",
            )
            .expect("deve associar pelo identificador de hardware único");

            assert_eq!(driver.0.as_deref(), Some("Microsoft"));
            assert_eq!(driver.1.as_deref(), Some("10.0.26100.9818"));
            assert_eq!(driver.2.as_deref(), Some("2006-06-21"));
            assert_eq!(driver.3.as_deref(), Some("monitor.inf"));
        }

        #[test]
        fn monitor_driver_association_rejects_ambiguous_hardware_ids() {
            let mut drivers = std::collections::HashMap::new();
            for instance in ["INSTANCE_A", "INSTANCE_B"] {
                drivers.insert(
                    format!(r"DISPLAY\GSM579C\{instance}"),
                    (
                        Some("Microsoft".into()),
                        None,
                        None,
                        Some("monitor.inf".into()),
                    ),
                );
            }

            assert!(find_monitor_driver(
                &drivers,
                r"MONITOR\GSM579C\{4D36E96E-E325-11CE-BFC1-08002BE10318}\0000",
            )
            .is_none());
        }

        #[test]
        fn monitor_driver_association_does_not_match_other_hardware_ids() {
            let mut drivers = std::collections::HashMap::new();
            drivers.insert(
                r"DISPLAY\DELA123\5&F4189D0&0&UID264".to_string(),
                (
                    Some("Microsoft".into()),
                    None,
                    None,
                    Some("monitor.inf".into()),
                ),
            );

            assert!(find_monitor_driver(
                &drivers,
                r"MONITOR\GSM579C\{4D36E96E-E325-11CE-BFC1-08002BE10318}\0000",
            )
            .is_none());
        }

        #[test]
        fn icm_enumeration_minus_one_means_no_profiles_not_api_failure() {
            assert!(icm_enumeration_has_no_profiles(-1));
            assert!(!icm_enumeration_has_no_profiles(0));
            assert!(!icm_enumeration_has_no_profiles(1));
        }

        #[test]
        fn icm_profile_format_is_detected_from_extension_case_insensitively() {
            assert_eq!(
                display_color_profile_format(
                    r"C:\Windows\System32\spool\drivers\color\sRGB Color Space Profile.icc"
                ),
                DisplayColorProfileFormat::Icc
            );
            assert_eq!(
                display_color_profile_format(r"C:\Profiles\legacy-monitor.ICM"),
                DisplayColorProfileFormat::Icm
            );
            assert_eq!(
                display_color_profile_format(r"C:\Profiles\profile.bin"),
                DisplayColorProfileFormat::Unknown
            );
        }

        #[test]
        fn generic_windows_monitor_name_is_not_commercial_name() {
            assert!(is_generic_monitor_name("Generic PnP Monitor"));
            assert!(!is_generic_monitor_name("LG M227WAP"));
        }

        #[test]
        fn system_time_is_formatted_as_utc_rfc3339() {
            let value = SystemTime {
                year: 2026,
                month: 11,
                day_of_week: 2,
                day: 17,
                hour: 8,
                minute: 15,
                second: 30,
                milliseconds: 0,
            };
            assert_eq!(format_system_time(&value), "2026-11-17T08:15:30Z");
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn collect_system_category(
) -> Result<(CategoryCollection<SystemCategory>, MachineIdentity), String> {
    windows::collect()
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn collect_system_category(
) -> Result<(CategoryCollection<SystemCategory>, MachineIdentity), String> {
    Err("O Inventário Técnico está disponível somente no Windows.".into())
}

#[cfg(target_os = "windows")]
pub(crate) fn collect_cpu_category() -> Result<CategoryCollection<CpuCategory>, String> {
    windows::collect_cpu_category()
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn collect_cpu_category() -> Result<CategoryCollection<CpuCategory>, String> {
    Err("O Inventário Técnico está disponível somente no Windows.".into())
}

#[cfg(target_os = "windows")]
pub(crate) fn collect_memory_category() -> Result<CategoryCollection<MemoryCategory>, String> {
    windows::collect_memory_category()
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn collect_memory_category() -> Result<CategoryCollection<MemoryCategory>, String> {
    Err("O Inventário Técnico está disponível somente no Windows.".into())
}

#[cfg(target_os = "windows")]
pub(crate) fn collect_firmware_category() -> Result<CategoryCollection<FirmwareCategory>, String> {
    windows::collect_firmware_category()
}

#[cfg(target_os = "windows")]
pub(crate) fn collect_display_category() -> Result<CategoryCollection<DisplayCategory>, String> {
    windows::collect_display_category()
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn collect_display_category() -> Result<CategoryCollection<DisplayCategory>, String> {
    Err("O Inventário Técnico está disponível somente no Windows.".into())
}

#[cfg(target_os = "windows")]
pub(crate) fn collect_audio_category() -> Result<CategoryCollection<AudioPeripheralCategory>, String>
{
    windows::collect_audio_category()
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn collect_audio_category() -> Result<CategoryCollection<AudioPeripheralCategory>, String>
{
    Err("O Inventário Técnico está disponível somente no Windows.".into())
}

#[cfg(target_os = "windows")]
pub(crate) fn collect_audio_enhancements_category(
) -> Result<CategoryCollection<AudioEnhancementsCategory>, String> {
    windows::collect_audio_enhancements_category()
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn collect_audio_enhancements_category(
) -> Result<CategoryCollection<AudioEnhancementsCategory>, String> {
    Err("Os aprimoramentos de áudio estão disponíveis somente no Windows.".into())
}

#[cfg(target_os = "windows")]
pub(crate) fn collect_gpu_category() -> Result<CategoryCollection<GpuCategory>, String> {
    windows::collect_gpu_category()
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn collect_gpu_category() -> Result<CategoryCollection<GpuCategory>, String> {
    Err("O Inventário Técnico está disponível somente no Windows.".into())
}

#[cfg(target_os = "windows")]
pub(crate) fn collect_network_category() -> Result<CategoryCollection<NetworkCategory>, String> {
    windows::collect_network_category()
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn collect_network_category() -> Result<CategoryCollection<NetworkCategory>, String> {
    Err("A coleta de rede está disponível somente no Windows.".into())
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn collect_firmware_category() -> Result<CategoryCollection<FirmwareCategory>, String> {
    Err("O Inventário Técnico está disponível somente no Windows.".into())
}
