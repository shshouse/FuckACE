mod overlay;
mod overlay_model;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use sysinfo::{Pid, ProcessesToUpdate, System};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use winreg::enums::*;
use winreg::RegKey;

#[derive(Debug, Serialize, Deserialize)]
struct RestrictResult {
    target_cores: Vec<u32>,
    sguard64_found: bool,
    sguard64_restricted: bool,
    sguardsvc64_found: bool,
    sguardsvc64_restricted: bool,
    ace_tray_found: bool,
    ace_tray_restricted: bool,
    ace_service_found: bool,
    ace_service_restricted: bool,
    message: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct SystemInfo {
    cpu_model: String,
    cpu_cores: usize,
    cpu_logical_cores: usize,
    os_name: String,
    os_version: String,
    is_admin: bool,
    total_memory_gb: f64,
    webview2_env: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct ProcessPerformance {
    pid: u32,
    name: String,
    cpu_usage: f32,
    memory_mb: f64,
    disk_total_read_bytes: u64,
    disk_total_write_bytes: u64,
}

struct AppState;

const TASK_NAME: &str = "FuckACE_AutoStart";
const MIN_TRIM_WORKING_SET_BYTES: usize = 15 * 1024 * 1024;
const TRIM_BATCH_YIELD_EVERY: usize = 12;

const MEMORY_CLEAN_PROTECTED_PROCESS_NAMES: &[&str] = &[
    // 内核 / 会话 / 内存压缩 / 驱动宿主（强行清空会触发全系统缺页风暴与冻屏）
    "system",
    "secure system",
    "registry",
    "memory compression",
    "vmmem",
    "vmmemwsl",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "fontdrvhost.exe",
    "dwm.exe",
    "wudfhost.exe",
    "spoolsv.exe",
    "dllhost.exe",
    "taskhostw.exe",
    "conhost.exe",
    // 桌面 Shell / 输入法钩子（被换出磁盘会导致键鼠焦点假死）/ 实时音频引擎
    "explorer.exe",
    "sihost.exe",
    "ctfmon.exe",
    "textinputhost.exe",
    "chsime.exe",
    "chtbrkr.exe",
    "audiodg.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "runtimebroker.exe",
    // 显卡驱动用户态容器与图层（被抽空极易导致画面冻结或黑屏闪烁）
    "nvdisplay.container.exe",
    "nvcontainer.exe",
    "nvsphelper64.exe",
    "nvidia overlay.exe",
    "nvidia share.exe",
    "atieclxx.exe",
    "atiesrxx.exe",
    "amdrsserv.exe",
    "amdow.exe",
    "radeonsoftware.exe",
    "igfxem.exe",
    "igfxhk.exe",
    "igfxcuiservice.exe",
    // 杀软实时监控守护进程（避免后续 OpenProcess 触发杀软自身缺页风暴）
    "msmpeng.exe",
    "nissrv.exe",
    "securityhealthservice.exe",
    "hipsdaemon.exe",
    "wsctrlsvc.exe",
    "usysdiag.exe",
    // 自身与 ACE 进程
    "fuckace.exe",
    "sguard64.exe",
    "sguard32.exe",
    "sguard.exe",
    "sguardsvc64.exe",
    "sguardsvc32.exe",
    "sguardsvc.exe",
    "ace-tray.exe",
    "ace-service64.exe",
    "ace-service32.exe",
    "ace-service.exe",
    "aceservice.exe",
    // 已收录及常见大型游戏主进程
    "deltaforceclient-win64-shipping.exe",
    "valorant-win64-shipping.exe",
    "league of legends.exe",
    "abinfinite-win64-shipping.exe",
    "discovery.exe",
    "nzfuture-win64-shipping.exe",
    "crossfire.exe",
    "cfhd.exe",
    "cfhd-the10thzone.exe",
    "cfhd-win64-shipping.exe",
    "dnf.exe",
    "nrc-win64-shipping.exe",
    "client-win64-shipping.exe",
    "pathofexile.exe",
    "pathofexilesteam.exe",
    "thedivision2.exe",
    "endfield.exe",
    "calabiyau-win64-shipping.exe",
    "nba2kol2.exe",
    "cs2.exe",
    "tslgame.exe",
    "r5apex.exe",
    "overwatch.exe",
    "cod.exe",
];

#[derive(Debug, Default)]
struct WorkingSetCleanStats {
    processes_total: usize,
    protected_skipped: usize,
    small_skipped: usize,
    processes_attempted: usize,
    processes_trimmed: usize,
}

const ALL_MONITORED_EXE_NAMES: &[&str] = &[
    "DeltaForceClient-Win64-Shipping.exe",
    "SGuard64.exe",
    "SGuard32.exe",
    "SGuardSvc64.exe",
    "SGuardSvc32.exe",
    "ACE-Tray.exe",
    "ACE-Service64.exe",
    "VALORANT-Win64-Shipping.exe",
    "League of Legends.exe",
    "ABInfinite-Win64-Shipping.exe",
    "discovery.exe",
    "NZFuture-Win64-Shipping.exe",
    "crossfire.exe",
    "DNF.exe",
    "NRC-Win64-Shipping.exe",
    "Client-Win64-Shipping.exe",
    "PathOfExile.exe",
    "PathOfExileSteam.exe",
    "TheDivision2.exe",
    "Endfield.exe",
    "Calabiyau-Win64-Shipping.exe",
    "NBA2KOL2.exe",
    "CFHD.exe",
    "CFHD-The10thZone.exe",
];

fn set_game_registry_priority(exe_name: &str, cpu: u32, io: u32) -> Result<String, String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let base_path = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options";
    let key_path = format!(r"{}\{}\PerfOptions", base_path, exe_name);

    match hklm.create_subkey(&key_path) {
        Ok((key, _)) => {
            key.set_value("CpuPriorityClass", &cpu)
                .map_err(|e| format!("{}:设置CPU优先级失败:{}", exe_name, e))?;
            key.set_value("IoPriority", &io)
                .map_err(|e| format!("{}:设置I/O优先级失败:{}", exe_name, e))?;
            Ok(format!("{}:设置成功(CPU:{},I/O:{})", exe_name, cpu, io))
        }
        Err(e) => Err(format!("{}:创建注册表项失败:{}", exe_name, e)),
    }
}

fn resolve_affinity(custom_cores: Option<Vec<u32>>) -> (Vec<u32>, u64, bool) {
    let mut system = System::new();
    system.refresh_cpu_all();
    let total_cores = system.cpus().len() as u32;

    if let Some(cores) = custom_cores {
        let mut valid: Vec<u32> = cores
            .into_iter()
            .filter(|core| *core < total_cores && *core < 64)
            .collect();
        valid.sort_unstable();
        valid.dedup();
        if !valid.is_empty() {
            let core_mask = valid.iter().fold(0u64, |mask, core| mask | (1u64 << core));
            return (valid, core_mask, true);
        }
    }

    let target_core = if total_cores > 0 { total_cores - 1 } else { 0 };
    (vec![target_core], 1u64 << target_core, false)
}

fn format_core_mask(core_mask: u64) -> String {
    (0..64)
        .filter(|core| core_mask & (1u64 << core) != 0)
        .map(|core| core.to_string())
        .collect::<Vec<String>>()
        .join(",")
}

fn set_process_affinity(pid: Pid, core_mask: u64) -> (bool, Option<String>) {
    unsafe {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, SetProcessAffinityMask, PROCESS_QUERY_INFORMATION, PROCESS_SET_INFORMATION,
        };

        let process_handle = OpenProcess(
            PROCESS_SET_INFORMATION | PROCESS_QUERY_INFORMATION,
            false,
            pid.as_u32(),
        );

        let handle = match process_handle {
            Ok(h) => h,
            Err(e) => {
                eprintln!("[进程亲和性] PID {} OpenProcess失败: {:?}", pid, e);
                return (false, Some(format!("打开进程失败: {:?}", e)));
            }
        };

        if handle.is_invalid() {
            eprintln!("进程亲和性PID {} 进程句柄无效", pid);
            return (false, Some("进程句柄无效".to_string()));
        }

        let result = SetProcessAffinityMask(handle, core_mask as usize);

        let _ = CloseHandle(handle);

        if let Err(e) = &result {
            eprintln!("进程亲和性PID {} SetProcessAffinityMask失败: {:?}", pid, e);
            return (false, Some(format!("设置亲和性失败: {:?}", e)));
        }

        (true, None)
    }
}

fn set_process_affinity_with_fallback(
    pid: Pid,
    primary_core_mask: u64,
) -> (bool, Option<String>, u64) {
    let (success, error) = set_process_affinity(pid, primary_core_mask);

    if success {
        return (success, error, primary_core_mask);
    }

    eprintln!("进程亲和性PID {} 绑定失败，尝试绑定到最后一个逻辑核心", pid);
    let mut system = System::new();
    system.refresh_cpu_all();
    let total_cores = system.cpus().len() as u32;
    let fallback_core = if total_cores > 0 { total_cores - 1 } else { 0 };
    let fallback_mask = 1u64 << fallback_core;

    let (fallback_success, fallback_error) = set_process_affinity(pid, fallback_mask);

    if fallback_success {
        eprintln!(
            "[进程亲和性] PID {} 备用方案成功，已绑定到核心 {}",
            pid, fallback_core
        );
        (true, None, fallback_mask)
    } else {
        (false, fallback_error, fallback_mask)
    }
}

fn set_process_priority(pid: Pid) -> (bool, Option<String>) {
    unsafe {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, SetPriorityClass, IDLE_PRIORITY_CLASS, PROCESS_QUERY_INFORMATION,
            PROCESS_SET_INFORMATION,
        };

        let process_handle = match OpenProcess(
            PROCESS_SET_INFORMATION | PROCESS_QUERY_INFORMATION,
            false,
            pid.as_u32(),
        ) {
            Ok(handle) => handle,
            Err(e) => {
                eprintln!("[进程优先级] PID {} OpenProcess失败: {:?}", pid, e);
                return (false, Some(format!("打开进程失败: {:?}", e)));
            }
        };

        if process_handle.is_invalid() {
            eprintln!("[进程优先级] PID {} 进程句柄无效", pid);
            return (false, Some("进程句柄无效".to_string()));
        }

        let result = SetPriorityClass(process_handle, IDLE_PRIORITY_CLASS);

        let _ = CloseHandle(process_handle);

        if let Err(e) = &result {
            eprintln!("[进程优先级] PID {} SetPriorityClass失败: {:?}", pid, e);
            return (false, Some(format!("设置优先级失败: {:?}", e)));
        }

        (true, None)
    }
}

fn set_process_efficiency_mode(pid: Pid) -> (bool, Option<String>) {
    unsafe {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, ProcessPowerThrottling, SetProcessInformation,
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
            PROCESS_QUERY_INFORMATION, PROCESS_SET_INFORMATION,
        };

        let process_handle = match OpenProcess(
            PROCESS_SET_INFORMATION | PROCESS_QUERY_INFORMATION,
            false,
            pid.as_u32(),
        ) {
            Ok(handle) => handle,
            Err(e) => {
                eprintln!("[效率模式] PID {} OpenProcess失败: {:?}", pid, e);
                return (false, Some(format!("打开进程失败: {:?}", e)));
            }
        };

        if process_handle.is_invalid() {
            eprintln!("[效率模式] PID {} 进程句柄无效", pid);
            return (false, Some("进程句柄无效".to_string()));
        }

        // PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION(0x4) 仅 Windows 11 支持，
        // Win10 上包含它会让整个调用失败(ERROR_INVALID_PARAMETER)；
        // 先全量设置，失败后降级为仅 EXECUTION_SPEED(0x1)
        let full_mask = PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;

        let mut throttling_state = PROCESS_POWER_THROTTLING_STATE {
            Version: 1,
            ControlMask: full_mask,
            StateMask: full_mask,
        };

        let mut result = SetProcessInformation(
            process_handle,
            ProcessPowerThrottling,
            &mut throttling_state as *mut _ as *mut _,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );

        if result.is_err() {
            let speed_only = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
            let mut fallback_state = PROCESS_POWER_THROTTLING_STATE {
                Version: 1,
                ControlMask: speed_only,
                StateMask: speed_only,
            };
            result = SetProcessInformation(
                process_handle,
                ProcessPowerThrottling,
                &mut fallback_state as *mut _ as *mut _,
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            );
        }

        let _ = CloseHandle(process_handle);

        if let Err(e) = &result {
            eprintln!("[效率模式] PID {} SetProcessInformation失败: {:?}", pid, e);
            return (false, Some(format!("设置效率模式失败: {:?}", e)));
        }

        (true, None)
    }
}

// 内核 PROCESSINFOCLASS::ProcessIoPriority(33)。SetProcessInformation 的 Win32
// 枚举没有 I/O 优先级这一项，必须走 ntdll!NtSetInformationProcess
const PROCESS_IO_PRIORITY_INFO_CLASS: u32 = 33;
const PROCESS_IO_PRIORITY_VERY_LOW: u32 = 0;

#[link(name = "ntdll")]
extern "system" {
    fn NtSetInformationProcess(
        process_handle: windows::Win32::Foundation::HANDLE,
        process_information_class: u32,
        process_information: *const core::ffi::c_void,
        information_length: u32,
    ) -> i32;
}

fn set_process_io_priority(pid: Pid) -> (bool, Option<String>) {
    unsafe {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_SET_INFORMATION,
        };

        let process_handle = match OpenProcess(
            PROCESS_SET_INFORMATION | PROCESS_QUERY_INFORMATION,
            false,
            pid.as_u32(),
        ) {
            Ok(handle) => handle,
            Err(e) => {
                eprintln!("[I/O优先级] PID {} OpenProcess失败: {:?}", pid, e);
                return (false, Some(format!("打开进程失败: {:?}", e)));
            }
        };

        if process_handle.is_invalid() {
            eprintln!("[I/O优先级] PID {} 进程句柄无效", pid);
            return (false, Some("进程句柄无效".to_string()));
        }

        let io_priority: u32 = PROCESS_IO_PRIORITY_VERY_LOW;
        let status = NtSetInformationProcess(
            process_handle,
            PROCESS_IO_PRIORITY_INFO_CLASS,
            &io_priority as *const _ as *const _,
            std::mem::size_of::<u32>() as u32,
        );

        let _ = CloseHandle(process_handle);

        if status != 0 {
            eprintln!(
                "[I/O优先级] PID {} NtSetInformationProcess失败: NTSTATUS {:#x}",
                pid, status
            );
            return (
                false,
                Some(format!("设置I/O优先级失败: NTSTATUS {:#x}", status)),
            );
        }

        (true, None)
    }
}

fn set_process_memory_priority(pid: Pid) -> (bool, Option<String>) {
    unsafe {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, SetProcessInformation, ProcessMemoryPriority,
            MEMORY_PRIORITY_INFORMATION, MEMORY_PRIORITY_VERY_LOW,
            PROCESS_QUERY_INFORMATION, PROCESS_SET_INFORMATION,
        };

        let process_handle = match OpenProcess(
            PROCESS_SET_INFORMATION | PROCESS_QUERY_INFORMATION,
            false,
            pid.as_u32(),
        ) {
            Ok(handle) => handle,
            Err(e) => {
                eprintln!("[内存优先级] PID {} OpenProcess失败: {:?}", pid, e);
                return (false, Some(format!("打开进程失败: {:?}", e)));
            }
        };

        if process_handle.is_invalid() {
            eprintln!("[内存优先级] PID {} 进程句柄无效", pid);
            return (false, Some("进程句柄无效".to_string()));
        }

        // SetProcessInformation 的 Win32 枚举中内存优先级是 ProcessMemoryPriority(0)，
        // 39 是内核编号 ProcessPagePriority，传 39 会固定返回 ERROR_INVALID_PARAMETER
        let memory_priority = MEMORY_PRIORITY_INFORMATION {
            MemoryPriority: MEMORY_PRIORITY_VERY_LOW,
        };
        let result = SetProcessInformation(
            process_handle,
            ProcessMemoryPriority,
            &memory_priority as *const _ as *const _,
            std::mem::size_of::<MEMORY_PRIORITY_INFORMATION>() as u32,
        );

        let _ = CloseHandle(process_handle);

        if let Err(e) = &result {
            eprintln!(
                "[内存优先级] PID {} SetProcessInformation失败: {:?}",
                pid, e
            );
            return (false, Some(format!("设置内存优先级失败: {:?}", e)));
        }

        (true, None)
    }
}

fn restrict_single_process(
    pid: Pid,
    enable_cpu_affinity: bool,
    enable_process_priority: bool,
    enable_efficiency_mode: bool,
    enable_io_priority: bool,
    enable_memory_priority: bool,
    core_mask: u64,
) -> (bool, Vec<String>) {
    let (affinity_ok, affinity_err, actual_mask) = if enable_cpu_affinity {
        set_process_affinity_with_fallback(pid, core_mask)
    } else {
        (false, None, 0)
    };
    let (priority_ok, priority_err) = if enable_process_priority {
        set_process_priority(pid)
    } else {
        (false, None)
    };

    let (efficiency_ok, eff_err) = if enable_efficiency_mode {
        set_process_efficiency_mode(pid)
    } else {
        (false, None)
    };
    let (io_priority_ok, io_err) = if enable_io_priority {
        set_process_io_priority(pid)
    } else {
        (false, None)
    };
    let (mem_priority_ok, mem_err) = if enable_memory_priority {
        set_process_memory_priority(pid)
    } else {
        (false, None)
    };

    let fail_detail = |name: &str, err: Option<String>| match err {
        Some(e) => format!("{}✗({})", name, e),
        None => format!("{}✗", name),
    };

    let mut details = Vec::new();
    if affinity_ok {
        details.push(format!("CPU亲和性→核心{}", format_core_mask(actual_mask)));
    } else if let Some(err) = &affinity_err {
        details.push(format!("CPU亲和性✗({})", err));
    } else {
        details.push("CPU亲和性✗".to_string());
    }
    if priority_ok {
        details.push("优先级→最低".to_string());
    } else if let Some(err) = &priority_err {
        details.push(format!("优先级✗({})", err));
    } else {
        details.push("优先级✗".to_string());
    }
    if efficiency_ok {
        details.push("效率模式✓".to_string());
    } else if enable_efficiency_mode {
        details.push(fail_detail("效率模式", eff_err));
    }
    if io_priority_ok {
        details.push("I/O优先级✓".to_string());
    } else if enable_io_priority {
        details.push(fail_detail("I/O优先级", io_err));
    }
    if mem_priority_ok {
        details.push("内存优先级✓".to_string());
    } else if enable_memory_priority {
        details.push(fail_detail("内存优先级", mem_err));
    }

    let restricted = affinity_ok || priority_ok || efficiency_ok || io_priority_ok || mem_priority_ok;
    (restricted, details)
}

fn restrict_target_processes(
    enable_cpu_affinity: bool,
    enable_process_priority: bool,
    enable_efficiency_mode: bool,
    enable_io_priority: bool,
    enable_memory_priority: bool,
    affinity_cores: Option<Vec<u32>>,
) -> RestrictResult {
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::All, true);

    let (target_cores, core_mask, is_custom) = resolve_affinity(affinity_cores);

    let slot_labels = [
        "SGuard64/32.exe",
        "SGuardSvc64/32.exe",
        "ACE-Tray.exe",
        "ACE-Service64/32.exe",
    ];
    let mut found = [false; 4];
    let mut restricted = [false; 4];
    let mut restricted_pids = Vec::new();

    let mut message = String::new();

    if !enable_debug_privilege() {
        message.push_str("警告: SeDebugPrivilege 提权失败，系统级进程可能无法优化\n");
    }

    let mode_parts: Vec<&str> = vec![
        if enable_cpu_affinity {
            "CPU亲和性"
        } else {
            ""
        },
        if enable_process_priority {
            "进程优先级"
        } else {
            ""
        },
        if enable_efficiency_mode {
            "效率模式"
        } else {
            ""
        },
        if enable_io_priority {
            "I/O优先级"
        } else {
            ""
        },
        if enable_memory_priority {
            "内存优先级"
        } else {
            ""
        },
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect();

    let mode_str = if mode_parts.is_empty() {
        "标准模式".to_string()
    } else {
        mode_parts.join("+")
    };
    message.push_str(&format!("优化模式: {}\n", mode_str));

    if is_custom {
        let core_list = target_cores
            .iter()
            .map(|core| core.to_string())
            .collect::<Vec<String>>()
            .join(",");
        message.push_str(&format!("绑定到自定义核心 {}\n", core_list));
    } else {
        message.push_str(&format!("绑定到最后一个逻辑核心 {}\n", target_cores[0]));
    }

    for (pid, process) in system.processes() {
        let actual_name = process.name().to_string_lossy();
        let Some(idx) = overlay_model::classify_ace_process_slot(&actual_name) else {
            continue;
        };

        found[idx] = true;
        let (ok, details) = restrict_single_process(
            *pid,
            enable_cpu_affinity,
            enable_process_priority,
            enable_efficiency_mode,
            enable_io_priority,
            enable_memory_priority,
            core_mask,
        );
        let details_str = details.join(", ");
        if ok {
            restricted[idx] = true;
            restricted_pids.push(pid.as_u32());
            message.push_str(&format!("{} (PID: {}) [{}]\n", actual_name, pid, details_str));
        } else {
            message.push_str(&format!(
                "{} (PID: {}) 所有优化均失败 [{}]\n",
                actual_name, pid, details_str
            ));
        }
    }

    for (idx, display_name) in slot_labels.iter().enumerate() {
        if !found[idx] {
            message.push_str(&format!("未找到{}进程\n", display_name));
        }
    }

    if !restricted_pids.is_empty() {
        overlay::record_restricted_pids(&restricted_pids);
    }

    RestrictResult {
        target_cores,
        sguard64_found: found[0],
        sguard64_restricted: restricted[0],
        sguardsvc64_found: found[1],
        sguardsvc64_restricted: restricted[1],
        ace_tray_found: found[2],
        ace_tray_restricted: restricted[2],
        ace_service_found: found[3],
        ace_service_restricted: restricted[3],
        message,
    }
}

#[tauri::command]
async fn restrict_processes(
    _state: State<'_, AppState>,
    enable_cpu_affinity: bool,
    enable_process_priority: bool,
    enable_efficiency_mode: bool,
    enable_io_priority: bool,
    enable_memory_priority: bool,
    affinity_cores: Option<Vec<u32>>,
) -> Result<RestrictResult, String> {
    let result = restrict_target_processes(
        enable_cpu_affinity,
        enable_process_priority,
        enable_efficiency_mode,
        enable_io_priority,
        enable_memory_priority,
        affinity_cores,
    );
    Ok(result)
}

fn enable_debug_privilege() -> bool {
    unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{CloseHandle, LUID};
        use windows::Win32::Security::{
            AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES,
            SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        let mut token_handle = windows::Win32::Foundation::HANDLE::default();

        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES,
            &mut token_handle,
        )
        .is_err()
        {
            eprintln!("[权限提升] OpenProcessToken失败");
            return false;
        }

        let mut luid = LUID::default();
        let privilege_name: Vec<u16> = "SeDebugPrivilege\0".encode_utf16().collect();

        if LookupPrivilegeValueW(PCWSTR::null(), PCWSTR(privilege_name.as_ptr()), &mut luid)
            .is_err()
        {
            eprintln!("[权限提升] LookupPrivilegeValueW失败");
            let _ = CloseHandle(token_handle);
            return false;
        }

        let mut tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };

        let result = AdjustTokenPrivileges(token_handle, false, Some(&mut tp), 0, None, None);

        let _ = CloseHandle(token_handle);

        if result.is_ok() {
            eprintln!("[权限提升] SeDebugPrivilege已启用");
            true
        } else {
            eprintln!("[权限提升] AdjustTokenPrivileges失败");
            false
        }
    }
}

fn is_elevated() -> bool {
    unsafe {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        let mut token_handle = windows::Win32::Foundation::HANDLE::default();

        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token_handle).is_err() {
            return false;
        }

        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut return_length: u32 = 0;

        let result = GetTokenInformation(
            token_handle,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut return_length,
        );

        let _ = CloseHandle(token_handle);

        result.is_ok() && elevation.TokenIsElevated != 0
    }
}


#[cfg(target_os = "windows")]
fn escape_xml_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(target_os = "windows")]
fn write_utf16_xml(path: &std::path::Path, xml: &str) -> Result<(), std::io::Error> {
    let mut bytes = Vec::with_capacity(2 + xml.len() * 2);
    bytes.extend_from_slice(&[0xff, 0xfe]);

    for unit in xml.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }

    std::fs::write(path, bytes)
}

#[cfg(target_os = "windows")]
fn create_autostart_task(exe_path: &str) -> Result<(), String> {
    let command = escape_xml_text(exe_path);
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>FuckACE Auto Start</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <Delay>PT10S</Delay>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{}</Command>
      <Arguments>--autostart</Arguments>
    </Exec>
  </Actions>
</Task>"#,
        command
    );

    let temp_dir = std::env::temp_dir();
    let xml_path = temp_dir.join("fuckace_task.xml");
    write_utf16_xml(&xml_path, &xml)
        .map_err(|e| format!("写入任务XML失败: {}", e))?;

    let xml_path_str = xml_path.to_string_lossy().to_string();

    let output = std::process::Command::new("schtasks")
        .args([
            "/create",
            "/tn",
            TASK_NAME,
            "/xml",
            &xml_path_str,
            "/f",
        ])
        .output()
        .map_err(|e| format!("执行schtasks失败: {}", e))?;

    let _ = std::fs::remove_file(&xml_path);

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!("创建计划任务失败: {}", stderr.trim()))
    }
}

#[cfg(target_os = "windows")]
fn delete_autostart_task() -> bool {
    std::process::Command::new("schtasks")
        .args(["/delete", "/tn", TASK_NAME, "/f"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
fn autostart_task_exists() -> bool {
    std::process::Command::new("schtasks")
        .args(["/query", "/tn", TASK_NAME])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
fn get_autostart_task_command_path() -> Option<String> {
    let output = std::process::Command::new("schtasks")
        .args(["/query", "/tn", TASK_NAME, "/xml"])
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    // schtasks 重定向输出时通常为UTF-16LE(带BOM)，兼容ANSI/UTF-8
    let bytes = &output.stdout;
    let xml = if bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] == 0xfe {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).to_string()
    };

    extract_task_command(&xml)
}

#[cfg(target_os = "windows")]
fn extract_task_command(xml: &str) -> Option<String> {
    let start = xml.find("<Command>")? + "<Command>".len();
    let end = xml[start..].find("</Command>")? + start;
    Some(xml[start..end].trim().to_string())
}

#[cfg(target_os = "windows")]
fn unescape_xml_text(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(target_os = "windows")]
fn paths_equivalent(left: &str, right: &str) -> bool {
    let normalize = |path: &str| path.replace('/', "\\").to_lowercase();
    normalize(left) == normalize(right)
}

#[cfg(target_os = "windows")]
fn self_heal_autostart_task() {
    // 任务不存在说明用户没开自启动，不处理
    let old_path = match get_autostart_task_command_path() {
        Some(path) => path,
        None => return,
    };

    let current_exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(_) => return,
    };
    let current_path = current_exe.to_string_lossy().to_string();

    if paths_equivalent(&unescape_xml_text(&old_path), &current_path) {
        return;
    }

    match create_autostart_task(&current_path) {
        Ok(()) => eprintln!(
            "[自启动自愈] 检测到exe路径已变化，已重建计划任务: {}",
            current_path
        ),
        Err(e) => eprintln!("[自启动自愈] 重建计划任务失败: {}", e),
    }
}

#[cfg(target_os = "windows")]
fn cleanup_legacy_registry_autostart() {
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey_with_flags(
        r"Software\Microsoft\Windows\CurrentVersion\Run",
        winreg::enums::KEY_WRITE,
    ) {
        let _ = key.delete_value("FuckACE");
    }
}

#[tauri::command]
async fn get_webview2_environment() -> String {
    #[cfg(target_os = "windows")]
    {
        use std::env;
        if let Ok(webview_path) = env::var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER") {
            if !webview_path.is_empty() {
                return "便携环境".to_string();
            }
        }
        if let Ok(exe_path) = env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                if exe_dir.join("webview2").exists() {
                    return "便携环境".to_string();
                }
            }
        }
        "本地环境".to_string()
    }

    #[cfg(not(target_os = "windows"))]
    {
        "非Windows平台".to_string()
    }
}

fn get_cpu_model_from_registry() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        let cpu_key = hklm
            .open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
            .ok()?;

        return cpu_key
            .get_value::<String, _>("ProcessorNameString")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
    }

    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

#[tauri::command]
async fn get_system_info() -> SystemInfo {
    let mut system = System::new();
    system.refresh_cpu_all();
    system.refresh_memory();

    let cpu_model = system
        .cpus()
        .first()
        .map(|cpu| cpu.brand().trim())
        .filter(|brand| !brand.is_empty())
        .map(|brand| brand.to_string())
        .or_else(get_cpu_model_from_registry)
        .unwrap_or_else(|| "Unknown".to_string());

    let cpu_cores = system.physical_core_count().unwrap_or(0);
    let cpu_logical_cores = system.cpus().len();

    let os_name = System::name().unwrap_or_else(|| "Unknown".to_string());
    let os_version = System::os_version().unwrap_or_else(|| "Unknown".to_string());

    let is_admin = is_elevated();

    let total_memory_gb = system.total_memory() as f64 / 1024.0 / 1024.0 / 1024.0;

    SystemInfo {
        cpu_model,
        cpu_cores,
        cpu_logical_cores,
        os_name,
        os_version,
        is_admin,
        total_memory_gb,
        webview2_env: get_webview2_environment().await,
    }
}

#[tauri::command]
async fn get_process_performance() -> Vec<ProcessPerformance> {
    let mut system = System::new();
    system.refresh_cpu_all();
    system.refresh_processes(ProcessesToUpdate::All, true);

    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    system.refresh_processes(ProcessesToUpdate::All, true);

    // sysinfo 返回的是"占单个逻辑核"的百分比，多线程可超过 100；
    // 除以逻辑核数换成占整机百分比，与任务管理器口径一致
    let logical_cores = system.cpus().len().max(1) as f32;

    let mut performances = Vec::new();

    for (pid, process) in system.processes() {
        let raw_name = process.name().to_string_lossy();
        if overlay_model::classify_ace_process_slot(&raw_name).is_some() {
            let disk = process.disk_usage();
            performances.push(ProcessPerformance {
                pid: pid.as_u32(),
                name: raw_name.to_string(),
                cpu_usage: process.cpu_usage() / logical_cores,
                memory_mb: process.memory() as f64 / 1024.0 / 1024.0,
                // 返回累计字节数,由前端跨采样做差分计算速率;
                // 窗口增量(read_bytes/written_bytes)只覆盖此处 200ms 刷新间隔,不能直接当速率用
                disk_total_read_bytes: disk.total_read_bytes,
                disk_total_write_bytes: disk.total_written_bytes,
            });
        }
    }

    overlay::ingest_performance_snapshot(&performances);

    performances
}

// 宿主窗口保住事件循环：tao在窗口集合为空时自动退出进程（→托盘消失）。
// 托盘化 = 只隐藏窗口，不销毁 webview 进程。
// 这样前端 React 和所有 setInterval（性能监控/内存状态/自动清理/自动限制）在托盘化后照常运行，
// 重开窗口瞬间恢复、监控状态全保留。隐藏的 webview 被 Chromium 节流，CPU 大幅下降但不归零。
fn show_main_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if let Err(e) = window.unminimize() {
        eprintln!("[窗口] unminimize 失败: {e}");
    }
    if let Err(e) = window.show() {
        eprintln!("[窗口] show 失败: {e}");
        return;
    }
    if let Err(e) = window.set_focus() {
        eprintln!("[窗口] set_focus 失败: {e}");
    }
}

fn hide_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
}

fn toggle_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let visible = window.is_visible().unwrap_or(false);
        let minimized = window.is_minimized().unwrap_or(false);
        if visible && !minimized {
            let _ = window.hide();
        } else {
            show_main_window(app);
        }
    }
}

// 托盘菜单句柄：前端状态变化时通过 sync_tray_state 更新状态行与开关勾选
pub(crate) struct TrayMenuState {
    status_item: MenuItem<tauri::Wry>,
    pub(crate) overlay_item: CheckMenuItem<tauri::Wry>,
    auto_restrict_item: CheckMenuItem<tauri::Wry>,
    autostart_item: CheckMenuItem<tauri::Wry>,
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let status = MenuItem::with_id(app, "status", "ACE: 未运行", false, None::<&str>)?;
    let restrict_now = MenuItem::with_id(app, "restrict-now", "立即优化 ACE", true, None::<&str>)?;
    let clean_now = MenuItem::with_id(app, "clean-now", "立即清理内存", true, None::<&str>)?;
    let overlay_toggle =
        CheckMenuItem::with_id(app, "toggle-overlay", "监控悬浮窗", true, false, None::<&str>)?;
    let auto_restrict =
        CheckMenuItem::with_id(app, "toggle-autorestrict", "自动优化", true, false, None::<&str>)?;
    let autostart =
        CheckMenuItem::with_id(app, "toggle-autostart", "开机自启", true, false, None::<&str>)?;
    let show = MenuItem::with_id(app, "show", "显示窗口", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &status,
            &PredefinedMenuItem::separator(app)?,
            &restrict_now,
            &clean_now,
            &PredefinedMenuItem::separator(app)?,
            &overlay_toggle,
            &auto_restrict,
            &autostart,
            &PredefinedMenuItem::separator(app)?,
            &show,
            &quit,
        ],
    )?;

    let _tray = TrayIconBuilder::with_id("main-tray")
        .tooltip("FuckACE")
        .icon(app.default_window_icon().unwrap().clone())
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: tauri::tray::MouseButton::Left,
                button_state: tauri::tray::MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main_window(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            "restrict-now" => {
                let _ = app.emit("tray://restrict-now", ());
            }
            "clean-now" => {
                let _ = app.emit("tray://clean-now", ());
            }
            "toggle-overlay" => {
                let _ = overlay::toggle_enabled(app);
            }
            "toggle-autorestrict" => {
                let _ = app.emit("tray://toggle-autorestrict", ());
            }
            "toggle-autostart" => {
                let _ = app.emit("tray://toggle-autostart", ());
            }
            "show" => {
                show_main_window(app);
            }
            "quit" => {
                std::process::exit(0);
            }
            _ => {}
        })
        .build(app)?;

    app.manage(TrayMenuState {
        status_item: status,
        overlay_item: overlay_toggle,
        auto_restrict_item: auto_restrict,
        autostart_item: autostart,
    });

    Ok(())
}

#[tauri::command]
fn sync_tray_state(
    app: AppHandle,
    state: State<'_, TrayMenuState>,
    status_text: String,
    auto_restrict: bool,
    autostart: bool,
) -> Result<(), String> {
    state
        .status_item
        .set_text(&status_text)
        .map_err(|e| format!("更新托盘状态失败: {e}"))?;
    state
        .auto_restrict_item
        .set_checked(auto_restrict)
        .map_err(|e| format!("更新自动优化开关失败: {e}"))?;
    state
        .autostart_item
        .set_checked(autostart)
        .map_err(|e| format!("更新开机自启开关失败: {e}"))?;

    if let Some(tray) = app.tray_by_id("main-tray") {
        let _ = tray.set_tooltip(Some(format!("FuckACE · {status_text}")));
    }

    Ok(())
}

#[tauri::command]
async fn show_close_dialog(app_handle: AppHandle) -> Result<String, String> {
    //最小化到托盘＞﹏＜(隐藏窗口+暂停渲染)
    hide_main_window(&app_handle);
    Ok("已最小化到托盘".to_string())
}

#[tauri::command]
async fn close_application(_app_handle: AppHandle) -> Result<String, String> {
    //退出FuckACE/(ㄒoㄒ)/~~
    std::process::exit(0);
}

fn get_exe_path() -> Result<String, String> {
    std::env::current_exe()
        .map_err(|e| format!("获取程序路径失败: {}", e))?
        .to_str()
        .ok_or_else(|| "路径转换失败".to_string())
        .map(|s| s.to_string())
}

#[tauri::command]
async fn enable_autostart() -> Result<String, String> {
    if !is_elevated() {
        return Err("需要管理员权限才能创建开机自启动计划任务".to_string());
    }

    let exe_path = get_exe_path()?;

    cleanup_legacy_registry_autostart();

    create_autostart_task(&exe_path)?;

    Ok("开机静默管理员自启动已启用".to_string())
}

#[tauri::command]
async fn disable_autostart() -> Result<String, String> {
    cleanup_legacy_registry_autostart();
    delete_autostart_task();

    Ok("开机自启动已禁用".to_string())
}

#[tauri::command]
async fn check_autostart() -> Result<bool, String> {
    Ok(autostart_task_exists())
}

#[tauri::command]
async fn lower_ace_priority() -> Result<String, String> {
    if !is_elevated() {
        return Err("需要管理员权限才能修改注册表".to_string());
    }
    let results: Vec<String> = [
        "SGuard64.exe",
        "SGuard32.exe",
        "SGuardSvc64.exe",
        "SGuardSvc32.exe",
        "ACE-Tray.exe",
        "ACE-Service64.exe",
    ]
    .iter()
    .map(|name| set_game_registry_priority(name, 1, 1).unwrap_or_else(|e| e))
    .collect();
    Ok(results.join("\n"))
}

#[tauri::command]
async fn raise_delta_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("DeltaForceClient-Win64-Shipping.exe", 3, 3)
}

#[tauri::command]
async fn raise_crossfire_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("crossfire.exe", 3, 3)
}

#[tauri::command]
async fn modify_valorant_registry_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("VALORANT-Win64-Shipping.exe", 3, 3)
}

#[tauri::command]
async fn raise_league_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("League of Legends.exe", 3, 3)
}

#[tauri::command]
async fn raise_arena_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("ABInfinite-Win64-Shipping.exe", 3, 3)
}

#[tauri::command]
async fn raise_finals_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("discovery.exe", 3, 3)
}

#[tauri::command]
async fn raise_nzfuture_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("NZFuture-Win64-Shipping.exe", 3, 3)
}

#[tauri::command]
async fn raise_dnf_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("DNF.exe", 3, 3)
}

#[tauri::command]
async fn raise_rocoworld_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("NRC-Win64-Shipping.exe", 3, 3)
}

#[tauri::command]
async fn raise_wutheringwaves_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("Client-Win64-Shipping.exe", 3, 3)
}

#[tauri::command]
async fn raise_poe1_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    let results: Vec<String> = ["PathOfExile.exe", "PathOfExileSteam.exe"]
        .iter()
        .map(|name| set_game_registry_priority(name, 3, 3).unwrap_or_else(|e| e))
        .collect();
    Ok(results.join("\n"))
}

#[tauri::command]
async fn raise_poe2_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("PathOfExileSteam.exe", 3, 3)
}

#[tauri::command]
async fn raise_division2_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("TheDivision2.exe", 3, 3)
}

#[tauri::command]
async fn raise_endfield_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("Endfield.exe", 3, 3)
}

#[tauri::command]
async fn raise_calabiyau_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("Calabiyau-Win64-Shipping.exe", 3, 3)
}

#[tauri::command]
async fn raise_nba2kol2_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    set_game_registry_priority("NBA2KOL2.exe", 3, 3)
}

#[tauri::command]
async fn raise_cfhd_priority() -> Result<String, String> {
    if !is_elevated() { return Err("需要管理员权限才能修改注册表".to_string()); }
    // CF HD 在不同渠道/模式下进程名不一致，两个已知名字都写入
    let results: Vec<String> = ["CFHD.exe", "CFHD-The10thZone.exe"]
        .iter()
        .map(|name| set_game_registry_priority(name, 3, 3).unwrap_or_else(|e| e))
        .collect();
    Ok(results.join("\n"))
}

#[tauri::command]
async fn check_registry_priority() -> Result<String, String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let base_path = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options";

    let mut results = Vec::new();

    for exe_name in ALL_MONITORED_EXE_NAMES {
        let key_path = format!(r"{}\{}\PerfOptions", base_path, exe_name);

        match hklm.open_subkey(&key_path) {
            Ok(key) => {
                let cpu_priority: Result<u32, _> = key.get_value("CpuPriorityClass");
                let io_priority: Result<u32, _> = key.get_value("IoPriority");

                let cpu_str = match cpu_priority {
                    Ok(v) => format!("CPU:{}", v),
                    Err(_) => "CPU:未设置".to_string(),
                };

                let io_str = match io_priority {
                    Ok(v) => format!("I/O:{}", v),
                    Err(_) => "I/O:未设置".to_string(),
                };

                results.push(format!("{}:[{},{}]", exe_name, cpu_str, io_str));
            }
            Err(_) => {
                results.push(format!("{}:未配置", exe_name));
            }
        }
    }

    Ok(results.join("\n"))
}

#[tauri::command]
async fn reset_registry_priority() -> Result<String, String> {
    if !is_elevated() {
        return Err("需要管理员权限才能修改注册表".to_string());
    }

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let base_path = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options";

    let mut results = Vec::new();

    for exe_name in ALL_MONITORED_EXE_NAMES {
        let exe_key_path = format!(r"{}\{}", base_path, exe_name);

        match hklm.open_subkey_with_flags(&exe_key_path, KEY_WRITE) {
            Ok(exe_key) => match exe_key.delete_subkey("PerfOptions") {
                Ok(_) => {
                    results.push(format!("{}:已恢复默认", exe_name));
                }
                Err(e) => {
                    results.push(format!("{}:删除失败:{}", exe_name, e));
                }
            },
            Err(_) => {
                results.push(format!("{}:未找到配置项", exe_name));
            }
        }
    }

    Ok(results.join("\n"))
}

fn enable_privilege(privilege_name: &str) -> bool {
    unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{CloseHandle, LUID};
        use windows::Win32::Security::{
            AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES,
            SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        let mut token_handle = windows::Win32::Foundation::HANDLE::default();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES,
            &mut token_handle,
        )
        .is_err()
        {
            return false;
        }

        let mut luid = LUID::default();
        let priv_wide: Vec<u16> = privilege_name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        if LookupPrivilegeValueW(PCWSTR::null(), PCWSTR(priv_wide.as_ptr()), &mut luid).is_err() {
            let _ = CloseHandle(token_handle);
            return false;
        }

        let mut tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };

        let result = AdjustTokenPrivileges(token_handle, false, Some(&mut tp), 0, None, None);
        let _ = CloseHandle(token_handle);
        result.is_ok()
    }
}

fn is_memory_clean_protected_process(process_name: &str) -> bool {
    let normalized_name = process_name.trim().to_lowercase();
    MEMORY_CLEAN_PROTECTED_PROCESS_NAMES
        .iter()
        .any(|protected_name| normalized_name == *protected_name)
}

fn is_worth_trimming_working_set(working_set_bytes: usize) -> bool {
    working_set_bytes >= MIN_TRIM_WORKING_SET_BYTES
}

fn collect_protected_tree_pids(
    pid_parent_pairs: &[(u32, u32)],
    root_pids: &[u32],
) -> std::collections::HashSet<u32> {
    let mut protected: std::collections::HashSet<u32> =
        root_pids.iter().copied().filter(|&pid| pid != 0).collect();

    loop {
        let mut added = false;
        for &(pid, parent_pid) in pid_parent_pairs {
            if pid != 0 && protected.contains(&parent_pid) && !protected.contains(&pid) {
                protected.insert(pid);
                added = true;
            }
        }
        if !added {
            break;
        }
    }

    protected
}

fn should_skip_process_for_memory_clean(
    pid: u32,
    process_name: &str,
    process_session_id: Option<u32>,
    current_session_id: Option<u32>,
    protected_tree: &std::collections::HashSet<u32>,
) -> bool {
    if pid == 0 || pid == 4 || protected_tree.contains(&pid) {
        return true;
    }

    // 跳过全部 Session 0 系统服务与内核宿主进程，只清理当前桌面会话的后台应用
    if let (Some(proc_sess), Some(cur_sess)) = (process_session_id, current_session_id) {
        if cur_sess > 0 && proc_sess != cur_sess {
            return true;
        }
    }

    is_memory_clean_protected_process(process_name)
}

#[cfg(target_os = "windows")]
#[link(name = "kernel32")]
extern "system" {
    fn ProcessIdToSessionId(dw_process_id: u32, p_session_id: *mut u32) -> i32;
}

#[cfg(target_os = "windows")]
fn query_process_session_id(pid: u32) -> Option<u32> {
    let mut session_id = 0u32;
    let ok = unsafe { ProcessIdToSessionId(pid, &mut session_id as *mut u32) };
    if ok != 0 {
        Some(session_id)
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn query_foreground_window_pid() -> Option<u32> {
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let mut fg_pid = 0u32;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut fg_pid));
        (fg_pid != 0).then_some(fg_pid)
    }
}

fn get_process_entry_name(
    entry: &windows::Win32::System::Diagnostics::ToolHelp::PROCESSENTRY32W,
) -> String {
    let end = entry
        .szExeFile
        .iter()
        .position(|character| *character == 0)
        .unwrap_or(entry.szExeFile.len());

    String::from_utf16_lossy(&entry.szExeFile[..end])
}

fn empty_safe_working_sets() -> WorkingSetCleanStats {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::ProcessStatus::{
        EmptyWorkingSet, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
    };

    let current_pid = std::process::id();
    let current_session = query_process_session_id(current_pid);
    let foreground_pid = query_foreground_window_pid();
    let mut stats = WorkingSetCleanStats::default();

    let mut entries: Vec<(u32, u32, String)> = Vec::with_capacity(256);

    unsafe {
        let snapshot = match CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            Ok(snapshot) => snapshot,
            Err(_) => return stats,
        };

        if snapshot.is_invalid() {
            return stats;
        }

        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                entries.push((
                    entry.th32ProcessID,
                    entry.th32ParentProcessID,
                    get_process_entry_name(&entry),
                ));

                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }

        let _ = CloseHandle(snapshot);
    }

    stats.processes_total = entries.len();

    let pid_parent_pairs: Vec<(u32, u32)> =
        entries.iter().map(|&(pid, ppid, _)| (pid, ppid)).collect();
    let mut roots = vec![current_pid];
    if let Some(fg_pid) = foreground_pid {
        if fg_pid != current_pid {
            roots.push(fg_pid);
        }
    }
    let protected_tree = collect_protected_tree_pids(&pid_parent_pairs, &roots);

    for (pid, _, process_name) in entries {
        let proc_session = query_process_session_id(pid);
        if should_skip_process_for_memory_clean(
            pid,
            &process_name,
            proc_session,
            current_session,
            &protected_tree,
        ) {
            stats.protected_skipped += 1;
            continue;
        }

        unsafe {
            let Ok(handle) = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA,
                false,
                pid,
            ) else {
                continue;
            };

            if handle.is_invalid() {
                continue;
            }

            // 抓大放小：跳过 < 15 MB 的微型进程，大幅减少无意义的内核锁与杀软回调开销
            let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let mem_ok = GetProcessMemoryInfo(handle, &mut pmc, pmc.cb).is_ok();
            if mem_ok && !is_worth_trimming_working_set(pmc.WorkingSetSize) {
                stats.small_skipped += 1;
                let _ = CloseHandle(handle);
                continue;
            }

            stats.processes_attempted += 1;
            let trimmed_ok = EmptyWorkingSet(handle).is_ok();
            let _ = CloseHandle(handle);

            if trimmed_ok {
                stats.processes_trimmed += 1;
                // 分批微让步：每修剪 12 个后台大进程微歇 3ms，抚平磁盘换页尖峰防止画面掉帧
                if stats.processes_trimmed % TRIM_BATCH_YIELD_EVERY == 0 {
                    std::thread::sleep(std::time::Duration::from_millis(3));
                }
            }
        }
    }

    stats
}

#[derive(Debug, Serialize, Deserialize)]
struct MemoryCleanStatus {
    memory_percent: f64,
    used_memory_gb: f64,
    total_memory_gb: f64,
}

#[tauri::command]
async fn get_memory_clean_status() -> MemoryCleanStatus {
    let mut system = System::new();
    system.refresh_memory();

    let total = system.total_memory() as f64;
    let used = system.used_memory() as f64;
    let memory_percent = if total > 0.0 { used / total * 100.0 } else { 0.0 };
    let total_gb = total / 1024.0 / 1024.0 / 1024.0;
    let used_gb = used / 1024.0 / 1024.0 / 1024.0;

    MemoryCleanStatus {
        memory_percent,
        used_memory_gb: used_gb,
        total_memory_gb: total_gb,
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct MemoryCleanResult {
    memory_freed_mb: f64,
    processes_trimmed: usize,
    processes_total: usize,
    messages: Vec<String>,
}

#[tauri::command]
async fn clean_memory_and_temp() -> MemoryCleanResult {
    let mut messages = Vec::new();

    let mut system_before = System::new();
    system_before.refresh_memory();
    let used_before = system_before.used_memory();

    // 不开启 SeDebugPrivilege（避免误触受保护内核/驱动宿主），在独立阻塞线程中执行修剪
    let (stats, quota_ok) = tokio::task::spawn_blocking(|| {
        let ok = enable_privilege("SeIncreaseQuotaPrivilege");
        (empty_safe_working_sets(), ok)
    })
    .await
    .unwrap_or_else(|_| (WorkingSetCleanStats::default(), false));

    if !quota_ok {
        messages.push("提示: SeIncreaseQuotaPrivilege 未获取，仅清理当前权限可达进程".to_string());
    }

    messages.push(format!(
        "安全清理完成，已修剪 {}/{} 个后台大内存进程工作集",
        stats.processes_trimmed, stats.processes_attempted
    ));
    messages.push(format!(
        "已跳过 {} 个系统/驱动/前台游戏保护进程及 {} 个 <15MB 微型进程",
        stats.protected_skipped, stats.small_skipped
    ));
    messages.push("已跳过系统缓存/Standby List清理，避免影响游戏资源缓存".to_string());

    tokio::time::sleep(std::time::Duration::from_millis(250)).await;

    let mut system_after = System::new();
    system_after.refresh_memory();
    let used_after = system_after.used_memory();
    let memory_freed_mb = if used_before > used_after {
        (used_before - used_after) as f64 / 1024.0 / 1024.0
    } else {
        0.0
    };
    messages.push(format!("内存释放 {:.1} MB", memory_freed_mb));

    MemoryCleanResult {
        memory_freed_mb,
        processes_trimmed: stats.processes_trimmed,
        processes_total: stats.processes_total,
        messages,
    }
}

#[tauri::command]
async fn save_report_to_desktop(image_base64: String, filename: String) -> Result<String, String> {
    use base64::Engine;

    let desktop = get_desktop_path()?;

    if !desktop.exists() {
        return Err("桌面路径不存在".to_string());
    }

    let data = base64::engine::general_purpose::STANDARD
        .decode(&image_base64)
        .map_err(|e| format!("解码图片失败: {}", e))?;

    let file_path = desktop.join(&filename);
    std::fs::write(&file_path, data).map_err(|e| format!("保存文件失败: {}", e))?;

    Ok(file_path.to_string_lossy().to_string())
}

fn get_desktop_path() -> Result<std::path::PathBuf, String> {
    use std::path::PathBuf;

    unsafe {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

        if let Ok(raw_path) = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) {
            let path = raw_path
                .to_string()
                .map(PathBuf::from)
                .map_err(|error| format!("解析桌面路径失败: {}", error));
            CoTaskMemFree(Some(raw_path.0 as *const _));

            if path.is_ok() {
                return path;
            }
        }
    }

    if let Ok(userprofile) = std::env::var("USERPROFILE") {
        return Ok(PathBuf::from(userprofile).join("Desktop"));
    }

    Err("无法获取桌面路径".to_string())
}

// ===== ACE 体检（只读诊断） =====

#[derive(Debug, Serialize)]
struct AceReportItem {
    level: String,
    title: String,
    detail: String,
}

#[derive(Debug, Serialize)]
struct AceInstallation {
    path: String,
    kind: String,
    size_mb: f64,
    files: usize,
    active: bool,
}

#[derive(Debug, Serialize)]
struct AceReport {
    installed: bool,
    processes: Vec<String>,
    services: Vec<String>,
    drivers: Vec<String>,
    installations: Vec<AceInstallation>,
    items: Vec<AceReportItem>,
}

fn ace_item(level: &str, title: &str, detail: &str) -> AceReportItem {
    AceReportItem {
        level: level.to_string(),
        title: title.to_string(),
        detail: detail.to_string(),
    }
}

fn path_size(path: &Path) -> u64 {
    if let Ok(metadata) = path.metadata() {
        if metadata.is_file() {
            return metadata.len();
        }
    }

    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            total += path_size(&entry.path());
        }
    }
    total
}

fn dir_footprint(path: &Path) -> (usize, u64) {
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut stack = vec![path.to_path_buf()];
    let mut visited = 0usize;

    while let Some(current) = stack.pop() {
        visited += 1;
        if visited > 20000 {
            break;
        }

        if let Ok(entries) = std::fs::read_dir(&current) {
            for entry in entries.flatten() {
                let entry_path = entry.path();
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => stack.push(entry_path),
                    Ok(_) => {
                        files += 1;
                        bytes += entry.metadata().map(|meta| meta.len()).unwrap_or(0);
                    }
                    _ => {}
                }
            }
        }
    }

    (files, bytes)
}

/// 把服务/驱动的 ImagePath 还原成可检查的绝对路径
fn resolve_image_path(raw: &str) -> PathBuf {
    let mut path = raw.trim().trim_matches('"').to_string();

    if let Some(stripped) = path.strip_prefix(r"\??\") {
        path = stripped.to_string();
    }

    let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:/Windows".to_string());

    if let Some(stripped) = path.strip_prefix(r"\SystemRoot\") {
        return PathBuf::from(format!(r"{}\{}", system_root, stripped));
    }

    if !path.contains(':') {
        return PathBuf::from(system_root).join(path);
    }

    for ext in [".exe", ".sys", ".dll"] {
        if let Some(pos) = path.to_lowercase().find(ext) {
            return PathBuf::from(&path[..pos + ext.len()]);
        }
    }

    PathBuf::from(path)
}

fn query_service_state(name: &str) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_MANAGER_CONNECT,
        SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_STATUS_PROCESS,
    };

    let name_wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT).ok()?;
        let service = OpenServiceW(scm, PCWSTR(name_wide.as_ptr()), SERVICE_QUERY_STATUS);

        let state = match service {
            Ok(handle) => {
                let mut status = SERVICE_STATUS_PROCESS::default();
                let mut needed = 0u32;
                let buffer = std::slice::from_raw_parts_mut(
                    &mut status as *mut SERVICE_STATUS_PROCESS as *mut u8,
                    std::mem::size_of::<SERVICE_STATUS_PROCESS>(),
                );
                let queried = QueryServiceStatusEx(handle, SC_STATUS_PROCESS_INFO, Some(buffer), &mut needed);
                let _ = CloseServiceHandle(handle);

                if queried.is_ok() {
                    let text = match status.dwCurrentState.0 {
                        1 => "已停止",
                        2 => "启动中",
                        3 => "停止中",
                        4 => "运行中",
                        5 => "继续中",
                        6 => "暂停中",
                        7 => "已暂停",
                        _ => "未知",
                    };
                    Some(text.to_string())
                } else {
                    None
                }
            }
            Err(_) => None,
        };

        let _ = CloseServiceHandle(scm);
        state
    }
}

fn start_type_text(start: u32) -> &'static str {
    match start {
        0 => "开机启动",
        1 => "系统启动",
        2 => "自动",
        3 => "手动",
        4 => "禁用",
        _ => "未知",
    }
}

/// 从 Steam 的 libraryfolders.vdf 读出所有游戏库根目录
fn steam_library_roots() -> Vec<PathBuf> {
    let mut steam_roots: Vec<PathBuf> = Vec::new();

    // 注册表里记录的 Steam 安装位置（最常见的情况不在 Program Files）
    for (hive, key, value) in [
        (HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
    ] {
        if let Ok(steam) = RegKey::predef(hive).open_subkey(key) {
            if let Ok(path) = steam.get_value::<String, _>(value) {
                let candidate = PathBuf::from(path.replace('/', "\\"));
                if candidate.is_dir() {
                    steam_roots.push(candidate);
                }
            }
        }
    }

    for env in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(base) = std::env::var_os(env) {
            let candidate = PathBuf::from(base).join("Steam");
            if candidate.is_dir() {
                steam_roots.push(candidate);
            }
        }
    }

    let mut libraries: Vec<PathBuf> = steam_roots.clone();

    for steam in &steam_roots {
        let vdf = steam.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = std::fs::read_to_string(&vdf) {
            for line in text.lines() {
                if !line.contains("\"path\"") {
                    continue;
                }

                if let Some(value) = line.split('"').nth(3) {
                    let path = PathBuf::from(value.replace("\\\\", "\\"));
                    if path.is_dir() {
                        libraries.push(path);
                    }
                }
            }
        }
    }

    libraries.sort();
    libraries.dedup();
    libraries
}

/// 在游戏目录内浅层查找游戏自带的 ACE 副本
fn scan_ace_dirs(root: &Path, depth: usize, budget: &mut usize, found: &mut Vec<PathBuf>) {
    if depth == 0 || *budget == 0 {
        return;
    }

    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        *budget = budget.saturating_sub(1);
        if *budget == 0 {
            return;
        }

        let path = entry.path();
        if !path.is_dir() {
            continue;
        }

        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name == "anticheatexpert" {
            found.push(path);
            continue;
        }

        // 跳过明显的资源目录，控制扫描成本
        if matches!(
            name.as_str(),
            "content" | "movies" | "audio" | "sound" | "textures" | "paks" | "localization"
        ) {
            continue;
        }

        scan_ace_dirs(&path, depth - 1, budget, found);
    }
}

#[tauri::command]
async fn get_ace_report() -> AceReport {
    let mut processes = Vec::new();
    let mut services = Vec::new();
    let mut drivers = Vec::new();
    let mut items = Vec::new();

    // 进程
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::All, true);
    let wanted = [
        "sguard64",
        "sguard32",
        "sguard",
        "sguardsvc64",
        "sguardsvc32",
        "sguardsvc",
        "ace-tray",
        "ace-service64",
        "ace-service32",
        "ace-service",
        "ace-base",
        "aceservice",
    ];

    let mut referenced_paths: Vec<PathBuf> = Vec::new();
    let mut process_dirs: Vec<PathBuf> = Vec::new();

    for (pid, process) in system.processes() {
        let name = process.name().to_string_lossy().to_lowercase();
        let stem = name.trim_end_matches(".exe");

        if !wanted.contains(&stem) {
            continue;
        }

        let exe = process
            .exe()
            .map(|p| p.to_path_buf())
            .unwrap_or_default();
        processes.push(format!("{} (PID {}) {}", process.name().to_string_lossy(), pid, exe.to_string_lossy()));

        if let Some(parent) = exe.parent() {
            process_dirs.push(parent.to_path_buf());
            referenced_paths.push(exe);
        }
    }

    // 服务与驱动：遍历 Services 注册表，覆盖 ace-base 这类改名形态
    let mut orphan_count = 0usize;
    let mut service_dirs: Vec<PathBuf> = Vec::new();
    let services_key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Services")
        .ok();

    if let Some(root) = services_key {
        for name in root.enum_keys().flatten() {
            let key = match root.open_subkey(&name) {
                Ok(key) => key,
                Err(_) => continue,
            };

            let image_path: String = match key.get_value("ImagePath") {
                Ok(value) => value,
                Err(_) => continue,
            };

            let lowered = image_path.to_lowercase();
            let is_ace = lowered.contains("anticheatexpert")
                || lowered.contains(r"\ace-")
                || lowered.contains("ace-base")
                || lowered.contains("sguard");

            if !is_ace {
                continue;
            }

            let service_type: u32 = key.get_value("Type").unwrap_or(0);
            let start: u32 = key.get_value("Start").unwrap_or(3);
            let resolved = resolve_image_path(&image_path);
            let exists = resolved.exists();

            if !exists {
                orphan_count += 1;
            }

            if let Some(parent) = resolved.parent() {
                service_dirs.push(parent.to_path_buf());
            }
            referenced_paths.push(resolved.clone());

            let state = query_service_state(&name).unwrap_or_else(|| "未知".to_string());
            let line = format!(
                "{} | {} | {} | {} | {}",
                name,
                state,
                start_type_text(start),
                if exists { "文件存在" } else { "文件缺失" },
                resolved.to_string_lossy()
            );

            if service_type & 0x3 != 0 {
                drivers.push(line);
            } else {
                services.push(line);
            }
        }
    }

    // 收集所有可能的安装位置
    let mut candidates: Vec<(PathBuf, &'static str)> = Vec::new();

    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        let global = PathBuf::from(program_files).join("AntiCheatExpert");
        if global.is_dir() {
            candidates.push((global, "全局安装"));
        }
    }

    if let Some(program_data) = std::env::var_os("ProgramData") {
        let data = PathBuf::from(program_data).join("AntiCheatExpert");
        if data.is_dir() {
            candidates.push((data, "数据目录"));
        }
    }

    for dir in process_dirs {
        candidates.push((dir, "进程所在目录"));
    }

    for dir in service_dirs {
        candidates.push((dir, "服务/驱动目录"));
    }

    // 游戏库内自带的副本
    let mut game_dirs: Vec<PathBuf> = Vec::new();
    let mut budget = 8000usize;
    for library in steam_library_roots() {
        let common = library.join("steamapps").join("common");
        if !common.is_dir() {
            continue;
        }
        if let Ok(entries) = std::fs::read_dir(&common) {
            for entry in entries.flatten() {
                let game_root = entry.path();
                if game_root.is_dir() {
                    scan_ace_dirs(&game_root, 3, &mut budget, &mut game_dirs);
                }
            }
        }
    }
    for dir in game_dirs {
        candidates.push((dir, "游戏内置副本"));
    }

    // 去重 + 排除被其他候选目录包含的子目录
    let mut installations: Vec<AceInstallation> = Vec::new();
    let mut seen: Vec<String> = Vec::new();

    let system_root = std::env::var("SystemRoot")
        .unwrap_or_else(|_| r"C://Windows".to_string())
        .to_lowercase();

    for (path, kind) in candidates {
        let key = path.to_string_lossy().to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        if !path.is_dir() {
            continue;
        }
        // 系统目录只是驱动落地位置，不算 ACE 安装
        if key.starts_with(&system_root) {
            continue;
        }

        seen.push(key.clone());

        let (files, bytes) = dir_footprint(&path);
        let lowered_path = key;
        let active = referenced_paths.iter().any(|referenced| {
            referenced
                .to_string_lossy()
                .to_lowercase()
                .starts_with(&lowered_path)
        });

        installations.push(AceInstallation {
            path: path.to_string_lossy().to_string(),
            kind: kind.to_string(),
            size_mb: (bytes as f64 / 1024.0 / 1024.0 * 10.0).round() / 10.0,
            files,
            active,
        });
    }

    // 去掉被父目录覆盖的条目（同一份安装只保留最外层）
    installations.sort_by(|a, b| a.path.len().cmp(&b.path.len()));
    let mut filtered: Vec<AceInstallation> = Vec::new();
    for installation in installations {
        let lowered = installation.path.to_lowercase();
        if filtered
            .iter()
            .any(|kept| lowered.starts_with(&kept.path.to_lowercase()))
        {
            continue;
        }
        filtered.push(installation);
    }

    let installed = !filtered.is_empty() || !services.is_empty() || !drivers.is_empty();

    if !installed {
        items.push(ace_item(
            "info",
            "未检测到 ACE",
            "没有找到 ACE 安装目录、服务或驱动。如果游戏正在运行，可能该游戏使用的是内置的轻量版本，或 ACE 尚未初始化。",
        ));
    } else {
        items.push(ace_item(
            "ok",
            "检测到 ACE 安装",
            "安装目录、服务或驱动至少存在一项，说明 ACE 已在本机落地。",
        ));

        let install_roots: Vec<&AceInstallation> = filtered
            .iter()
            .filter(|item| item.kind != "数据目录")
            .collect();
        let active_count = install_roots.iter().filter(|item| item.active).count();

        if install_roots.len() > 1 {
            items.push(ace_item(
                "warn",
                &format!("检测到 {} 处 ACE 副本", install_roots.len()),
                &format!(
                    "其中 {} 处正在被进程或服务引用。游戏目录内的副本属于游戏本体，删除后启动器会重新校验下载，不建议手动清理。",
                    active_count
                ),
            ));
        } else if install_roots.len() == 1 {
            items.push(ace_item("ok", "只有一处 ACE 安装", "没有发现重复副本。"));
        }

        if processes.is_empty() {
            items.push(ace_item(
                "warn",
                "当前没有 ACE 进程",
                "只能看到服务/驱动。部分游戏把 ACE 合入游戏主程序或以驱动形式接入，此时按进程名识别和优化的方式不适用。",
            ));
        } else {
            items.push(ace_item(
                "info",
                &format!("检测到 {} 个 ACE 进程", processes.len()),
                "进程存在，主动优化可用。",
            ));
        }

        if orphan_count > 0 {
            items.push(ace_item(
                "info",
                &format!("{} 个服务/驱动条目暂无对应文件", orphan_count),
                "这些条目可能是旧版本残留，也可能是游戏运行时临时创建的动态条目，先重启后复查；确认游戏不依赖后再考虑清理。",
            ));
        }

        let loaded = PathBuf::from(r"C:/Windows/System32/drivers/ACE-BASE.sys");
        let packaged = PathBuf::from(r"C:/Program Files/AntiCheatExpert/ACE-BASE.sys");
        if let (Ok(loaded_meta), Ok(packaged_meta)) = (loaded.metadata(), packaged.metadata()) {
            if let (Ok(loaded_time), Ok(packaged_time)) = (loaded_meta.modified(), packaged_meta.modified()) {
                if packaged_time > loaded_time {
                    items.push(ace_item(
                        "warn",
                        "驱动包比系统已加载的更新",
                        "安装目录里的驱动比系统目录里的新，可能是升级待重启生效；如果重启后仍不一致，建议重新安装 ACE。",
                    ));
                }
            }
        }
    }

    AceReport {
        installed,
        processes,
        services,
        drivers,
        installations: filtered,
        items,
    }
}


// ===== 显卡型号伪装（只改 DeviceDesc，不动 HardwareID） =====

const ENUM_PCI: &str = r"SYSTEM\CurrentControlSet\Enum\PCI";
const DISPLAY_CLASS_GUID: &str = "{4d36e968-e325-11ce-bfc1-08002be10318}";

#[derive(Debug, Serialize, Deserialize, Clone)]
struct GpuBackup {
    registry_path: String,
    original_device_desc: String,
    spoofed_device_desc: String,
    timestamp: String,
}

#[derive(Debug, Serialize)]
struct GpuAdapter {
    registry_path: String,
    instance_id: String,
    name: String,
    raw_device_desc: String,
    spoofed: bool,
    original_name: Option<String>,
}

fn gpu_backup_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| {
        PathBuf::from(base)
            .join("FuckACE")
            .join("gpu-backups.json")
    })
}

fn load_gpu_backups() -> Vec<GpuBackup> {
    let Some(path) = gpu_backup_path() else {
        return Vec::new();
    };

    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<GpuBackup>>(&text).ok())
        .unwrap_or_default()
}

fn save_gpu_backups(backups: &[GpuBackup]) -> Result<(), String> {
    let path = gpu_backup_path().ok_or("无法定位 LOCALAPPDATA")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建备份目录失败: {}", e))?;
    }

    let text = serde_json::to_string_pretty(backups).map_err(|e| format!("序列化备份失败: {}", e))?;
    std::fs::write(path, text).map_err(|e| format!("写入备份失败: {}", e))
}

/// DeviceDesc 可能是 "@nvlddmkm.inf,%nvidia_dev.2684%;NVIDIA GeForce RTX 4090" 这种格式
fn parse_display_name(raw: &str) -> String {
    let name = raw.rsplit(';').next().unwrap_or(raw).trim();
    name.trim_start_matches('@').to_string()
}

#[tauri::command]
fn list_gpu_adapters() -> Result<Vec<GpuAdapter>, String> {
    let pci = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(ENUM_PCI)
        .map_err(|e| format!("打开 PCI 枚举失败: {}", e))?;

    let backups = load_gpu_backups();
    let mut adapters = Vec::new();

    for device in pci.enum_keys().flatten() {
        let Ok(device_key) = pci.open_subkey(&device) else {
            continue;
        };

        let device_guid: String = device_key.get_value("ClassGUID").unwrap_or_default();

        for instance in device_key.enum_keys().flatten() {
            let Ok(instance_key) = device_key.open_subkey(&instance) else {
                continue;
            };

            // ClassGUID 通常只写在实例键上，设备键为空
            let guid: String = instance_key
                .get_value("ClassGUID")
                .unwrap_or_else(|_| device_guid.clone());

            if !guid.is_empty() && !guid.eq_ignore_ascii_case(DISPLAY_CLASS_GUID) {
                continue;
            }

            let raw: String = instance_key.get_value("DeviceDesc").unwrap_or_default();
            if raw.is_empty() {
                continue;
            }

            let name = parse_display_name(&raw);
            let registry_path = format!(r"{}\{}\{}", ENUM_PCI, device, instance);
            let backup = backups
                .iter()
                .find(|backup| backup.registry_path == registry_path);

            // 自定义伪装名可能不含厂商关键词；只要有备份记录就保留，
            // 否则这张卡会从列表消失，界面上的"恢复原始型号"也会跟着没了
            let lowered = name.to_lowercase();
            if backup.is_none()
                && !["nvidia", "amd", "radeon", "intel", "arc"]
                    .iter()
                    .any(|keyword| lowered.contains(keyword))
            {
                continue;
            }

            let instance_id = format!(r"PCI\{}\{}", device, instance);
            let spoofed = backup
                .map(|backup| backup.spoofed_device_desc == raw)
                .unwrap_or(false);
            let original_name = backup.map(|backup| {
                parse_display_name(&backup.original_device_desc)
            });

            adapters.push(GpuAdapter {
                registry_path,
                instance_id,
                name,
                raw_device_desc: raw,
                spoofed,
                original_name,
            });
        }
    }

    Ok(adapters)
}

#[tauri::command]
fn apply_gpu_spoof(registry_path: String, target_name: String) -> Result<String, String> {
    if !is_elevated() {
        return Err("需要管理员权限才能修改显卡信息".to_string());
    }

    let target_name = target_name.trim().to_string();
    if target_name.is_empty() || target_name.len() > 64 {
        return Err("型号名称不合法".to_string());
    }

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hklm
        .open_subkey_with_flags(&registry_path, KEY_READ | KEY_WRITE)
        .map_err(|e| format!("无法打开显卡注册表项（请确认以管理员身份运行）: {}", e))?;

    let original: String = key
        .get_value("DeviceDesc")
        .map_err(|e| format!("读取原始型号失败: {}", e))?;

    let mut backups = load_gpu_backups();

    match backups.iter_mut().find(|backup| backup.registry_path == registry_path) {
        // 已经改过一次：保留首次记录的原始值，只更新当前伪装成的名称，
        // 否则改第二次后界面会认不出"已伪装"，恢复按钮就消失了
        Some(existing) => existing.spoofed_device_desc = target_name.clone(),
        None => {
            let timestamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs().to_string())
                .unwrap_or_default();

            backups.push(GpuBackup {
                registry_path: registry_path.clone(),
                original_device_desc: original.clone(),
                spoofed_device_desc: target_name.clone(),
                timestamp,
            });
        }
    }

    save_gpu_backups(&backups)?;

    key.set_value("DeviceDesc", &target_name)
        .map_err(|e| format!("写入型号失败: {}", e))?;

    Ok(format!("已改为 {}，开游戏前修改即可生效", target_name))
}

#[tauri::command]
fn restore_gpu_names() -> Result<String, String> {
    if !is_elevated() {
        return Err("需要管理员权限才能修改显卡信息".to_string());
    }

    let backups = load_gpu_backups();
    if backups.is_empty() {
        return Err("没有可恢复的备份记录".to_string());
    }

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut restored = Vec::new();

    for backup in &backups {
        let key = match hklm.open_subkey_with_flags(&backup.registry_path, KEY_READ | KEY_WRITE) {
            Ok(key) => key,
            Err(_) => continue,
        };

        if key.set_value("DeviceDesc", &backup.original_device_desc).is_ok() {
            restored.push(parse_display_name(&backup.original_device_desc));
        }
    }

    if restored.is_empty() {
        return Err("恢复失败，注册表项可能已被系统改写".to_string());
    }

    save_gpu_backups(&[])?;
    Ok(format!("已恢复为 {}，开游戏前恢复即可生效", restored.join("、")))
}

// ===== 着色器缓存清理（可选步骤） =====

#[derive(Debug, Serialize)]
struct ShaderCacheItem {
    label: String,
    path: String,
    bytes: u64,
}

#[derive(Debug, Serialize)]
struct ShaderCacheInfo {
    total_bytes: u64,
    items: Vec<ShaderCacheItem>,
}

#[derive(Debug, Serialize)]
struct ShaderCleanResult {
    freed_bytes: u64,
    removed_count: usize,
    skipped_count: usize,
}

fn shader_cache_targets() -> Vec<(&'static str, PathBuf)> {
    let mut targets = Vec::new();

    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let base = PathBuf::from(local);
        let candidates = [
            ("DirectX 着色器缓存", "D3DSCache"),
            ("NVIDIA DXCache", "NVIDIA\\DXCache"),
            ("NVIDIA GLCache", "NVIDIA\\GLCache"),
            ("AMD DxCache", "AMD\\DxCache"),
            ("AMD DxcCache", "AMD\\DxcCache"),
            ("Intel 着色器缓存", "Intel\\ShaderCache"),
        ];

        for (label, relative) in candidates {
            let path = base.join(relative);
            if path.is_dir() {
                targets.push((label, path));
            }
        }
    }

    targets
}

#[tauri::command]
async fn get_shader_cache_info() -> ShaderCacheInfo {
    let mut items = Vec::new();

    for (label, path) in shader_cache_targets() {
        let bytes = path_size(&path);
        if bytes == 0 {
            continue;
        }

        items.push(ShaderCacheItem {
            label: label.to_string(),
            path: path.to_string_lossy().to_string(),
            bytes,
        });
    }

    items.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    let total_bytes = items.iter().map(|item| item.bytes).sum();

    ShaderCacheInfo { total_bytes, items }
}

#[tauri::command]
async fn clean_shader_caches() -> ShaderCleanResult {
    let mut freed_bytes = 0u64;
    let mut removed_count = 0usize;
    let mut skipped_count = 0usize;

    for (_, path) in shader_cache_targets() {
        let Ok(entries) = std::fs::read_dir(&path) else {
            continue;
        };

        for entry in entries.flatten() {
            let entry_path = entry.path();
            let size = path_size(&entry_path);
            let result = if entry_path.is_dir() {
                std::fs::remove_dir_all(&entry_path)
            } else {
                std::fs::remove_file(&entry_path)
            };

            match result {
                Ok(_) => {
                    freed_bytes += size;
                    removed_count += 1;
                }
                Err(_) => skipped_count += 1,
            }
        }
    }

    ShaderCleanResult {
        freed_bytes,
        removed_count,
        skipped_count,
    }
}

#[tauri::command]
fn set_overlay_config(
    app: AppHandle,
    enabled: bool,
    position: String,
) -> Result<overlay_model::OverlayConfig, String> {
    let pos = overlay_model::OverlayPosition::from_str_lossy(&position);
    Ok(overlay::set_config(&app, enabled, pos))
}

#[tauri::command]
fn get_overlay_config() -> overlay_model::OverlayConfig {
    overlay::get_config()
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_process::init())
        .manage(AppState)
        .setup(|app| {
            setup_tray(app.handle())?;
            overlay::init_overlay(app.handle().clone());
            #[cfg(target_os = "windows")]
            std::thread::spawn(self_heal_autostart_task);
            let args: Vec<String> = std::env::args().collect();
            let is_autostart = args.iter().any(|a| a == "--autostart");
            if !is_autostart {
                show_main_window(app.handle());
            }
            // 自启动时 main 窗口为 visible:false，但 webview 仍创建，前端照常跑更新检测
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                hide_main_window(window.app_handle());
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            restrict_processes,
            get_system_info,
            get_process_performance,
            show_close_dialog,
            close_application,
            enable_autostart,
            disable_autostart,
            check_autostart,
            lower_ace_priority,
            raise_delta_priority,
            modify_valorant_registry_priority,
            raise_league_priority,
            raise_arena_priority,
            raise_finals_priority,
            raise_nzfuture_priority,
            check_registry_priority,
            reset_registry_priority,
            save_report_to_desktop,
            raise_crossfire_priority,
            raise_dnf_priority,
            raise_rocoworld_priority,
            raise_wutheringwaves_priority,
            raise_poe1_priority,
            raise_poe2_priority,
            raise_division2_priority,
            raise_endfield_priority,
            raise_calabiyau_priority,
            raise_nba2kol2_priority,
            raise_cfhd_priority,
            get_memory_clean_status,
            clean_memory_and_temp,
            sync_tray_state,
            get_ace_report,
            list_gpu_adapters,
            apply_gpu_spoof,
            restore_gpu_names,
            get_shader_cache_info,
            clean_shader_caches,
            set_overlay_config,
            get_overlay_config,

        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod memory_clean_tests {
    use super::*;

    #[test]
    fn protected_tree_includes_self_and_foreground_descendants_but_not_unrelated_siblings() {
        // explorer(100) -> FuckACE(200) -> msedgewebview2(201) -> msedgewebview2_gpu(202)
        // explorer(100) -> UnrelatedGame(300) -> GameHelper(301)
        // explorer(100) -> WeGame(400) -> msedgewebview2(401)
        let pairs = vec![
            (100, 1),
            (200, 100),
            (201, 200),
            (202, 201),
            (300, 100),
            (301, 300),
            (400, 100),
            (401, 400),
        ];
        let tree = collect_protected_tree_pids(&pairs, &[200, 300]);
        assert!(tree.contains(&200));
        assert!(tree.contains(&201));
        assert!(tree.contains(&202));
        assert!(tree.contains(&300));
        assert!(tree.contains(&301));
        assert!(!tree.contains(&100));
        assert!(!tree.contains(&400));
        assert!(!tree.contains(&401), "其他后台软件内嵌的 WebView2 仍应允许被清理");
    }

    #[test]
    fn skip_policy_protects_session0_gpu_ime_av_and_games_while_allowing_ram_hogs() {
        let protected_tree: std::collections::HashSet<u32> = [200, 201, 300].into_iter().collect();

        // Session 0 系统服务进程一律跳过（无需靠名字枚举兜底）
        assert!(should_skip_process_for_memory_clean(
            888,
            "SomeDriverService.exe",
            Some(0),
            Some(1),
            &protected_tree,
        ));

        // 冻屏高危进程（内核压缩、显卡驱动、输入法、音频、杀软、已收录游戏）必须保护
        for critical in [
            "Memory Compression",
            "Secure System",
            "WUDFHost.exe",
            "NVDisplay.Container.exe",
            "nvcontainer.exe",
            "atieclxx.exe",
            "amdrsserv.exe",
            "igfxEM.exe",
            "ctfmon.exe",
            "TextInputHost.exe",
            "ChsIME.exe",
            "audiodg.exe",
            "sihost.exe",
            "MsMpEng.exe",
            "HipsDaemon.exe",
            "CFHD.exe",
            "CFHD-The10thZone.exe",
            "NBA2KOL2.exe",
        ] {
            assert!(
                should_skip_process_for_memory_clean(
                    999,
                    critical,
                    Some(1),
                    Some(1),
                    &protected_tree,
                ),
                "漏保高危进程: {critical}"
            );
        }

        // FuckACE 自身子进程树与当前前台游戏进程树必须保护
        assert!(should_skip_process_for_memory_clean(
            201,
            "msedgewebview2.exe",
            Some(1),
            Some(1),
            &protected_tree,
        ));
        assert!(should_skip_process_for_memory_clean(
            300,
            "UnknownNewSteamGame.exe",
            Some(1),
            Some(1),
            &protected_tree,
        ));

        // 真正的后台吃内存大户（浏览器、聊天软件、平台内嵌网页）必须放行清理
        for hog in [
            "chrome.exe",
            "msedge.exe",
            "QQ.exe",
            "WeChatAppEx.exe",
            "steamwebhelper.exe",
            "KOOK.exe",
            "Discord.exe",
            "wegame.exe",
            "msedgewebview2.exe", // 非自身子进程树的第三方后台 WebView2
        ] {
            assert!(
                !should_skip_process_for_memory_clean(
                    5000,
                    hog,
                    Some(1),
                    Some(1),
                    &protected_tree,
                ),
                "误伤保护了本应清理的后台内存大户: {hog}"
            );
        }
    }

    #[test]
    fn working_set_threshold_skips_tiny_processes_under_15mb() {
        assert!(!is_worth_trimming_working_set(4 * 1024 * 1024));
        assert!(!is_worth_trimming_working_set(15 * 1024 * 1024 - 1));
        assert!(is_worth_trimming_working_set(15 * 1024 * 1024));
        assert!(is_worth_trimming_working_set(400 * 1024 * 1024));
    }
}
