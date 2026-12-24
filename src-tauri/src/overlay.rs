use crate::overlay_model::{
    compute_inline_hud_layout, compute_overlay_origin, format_cpu, format_io, format_mem,
    sync_and_resolve_status, BgraCanvas, InlineTextWidths, IoTracker, OverlayAceStatus,
    OverlayConfig, OverlayHistory, OverlayPosition, OverlaySample,
};
use std::collections::HashSet;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use sysinfo::{ProcessesToUpdate, System};
use tauri::{AppHandle, Emitter, Manager};

const ACE_TARGETS: &[&str] = &[
    "sguard64.exe",
    "sguardsvc64.exe",
    "ace-tray.exe",
    "ace-service64.exe",
];

#[cfg(target_os = "windows")]
const WM_OVERLAY_REFRESH: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;
#[cfg(target_os = "windows")]
const HOTKEY_ID_TOGGLE: i32 = 1;
#[cfg(target_os = "windows")]
const VK_O_KEY: u32 = 0x4F;

#[cfg(target_os = "windows")]
#[derive(Clone, Copy)]
struct SendHwnd(windows::Win32::Foundation::HWND);

#[cfg(target_os = "windows")]
unsafe impl Send for SendHwnd {}
#[cfg(target_os = "windows")]
unsafe impl Sync for SendHwnd {}

struct OverlayShared {
    config: OverlayConfig,
    status: OverlayAceStatus,
    history: OverlayHistory,
    io_tracker: IoTracker,
    last_sampled_at: Option<Instant>,
    active_pids: Vec<u32>,
    restricted_pids: HashSet<u32>,
    generation: u64,
    #[cfg(target_os = "windows")]
    hwnd: Option<SendHwnd>,
}

impl Default for OverlayShared {
    fn default() -> Self {
        Self {
            config: OverlayConfig::default(),
            status: OverlayAceStatus::NotRunning,
            history: OverlayHistory::new(),
            io_tracker: IoTracker::new(),
            last_sampled_at: None,
            active_pids: Vec::new(),
            restricted_pids: HashSet::new(),
            generation: 0,
            #[cfg(target_os = "windows")]
            hwnd: None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct ConfigTransition {
    notify_sampler: bool,
    immediate_window_refresh: bool,
}

impl OverlayShared {
    fn apply_config(&mut self, next: OverlayConfig) -> ConfigTransition {
        let enabled_changed = self.config.enabled != next.enabled;
        let became_enabled = !self.config.enabled && next.enabled;
        let position_changed = self.config.position != next.position;

        if became_enabled {
            self.generation = self.generation.wrapping_add(1);
        }
        self.config = next;

        let has_warm_history = !self.history.samples().is_empty();
        let immediate_window_refresh = (!next.enabled && enabled_changed)
            || (next.enabled && has_warm_history && (became_enabled || position_changed));

        ConfigTransition {
            notify_sampler: enabled_changed,
            immediate_window_refresh,
        }
    }

    fn record_restricted(&mut self, pids: &[u32]) -> bool {
        for &pid in pids {
            self.restricted_pids.insert(pid);
        }
        let mut status_upgraded = false;
        if !self.active_pids.is_empty()
            && self
                .active_pids
                .iter()
                .all(|pid| self.restricted_pids.contains(pid))
            && self.status != OverlayAceStatus::Restricted
        {
            self.status = OverlayAceStatus::Restricted;
            status_upgraded = true;
        }
        self.config.enabled && status_upgraded && !self.history.samples().is_empty()
    }

    fn ingest_external_sample(
        &mut self,
        active_pids: Vec<u32>,
        sample: OverlaySample,
        now: Instant,
    ) -> bool {
        self.active_pids = active_pids.clone();
        self.status = sync_and_resolve_status(&active_pids, &mut self.restricted_pids);
        self.history.push(sample);
        self.last_sampled_at = Some(now);
        self.config.enabled
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    fn apply_sample(&mut self, generation: u64, active_pids: Vec<u32>, sample: OverlaySample) -> bool {
        if !self.config.enabled || self.generation != generation {
            return false;
        }
        self.ingest_external_sample(active_pids, sample, Instant::now())
    }
}

fn resolve_effective_dpi(override_dpi: Option<u32>, window_dpi: u32, system_dpi: u32) -> u32 {
    override_dpi
        .filter(|&d| d > 0)
        .or_else(|| (window_dpi > 0).then_some(window_dpi))
        .or_else(|| (system_dpi > 0).then_some(system_dpi))
        .unwrap_or(96)
}

fn resources_complete(
    has_layered: bool,
    has_scratch: bool,
    has_canvas: bool,
    has_title_font: bool,
    has_mono_font: bool,
) -> bool {
    has_layered && has_scratch && has_canvas && has_title_font && has_mono_font
}

struct OverlayService {
    state: Mutex<OverlayShared>,
    condvar: Condvar,
    app: AppHandle,
}

static OVERLAY_SERVICE: OnceLock<Arc<OverlayService>> = OnceLock::new();

pub fn init_overlay(app: AppHandle) {
    let service = Arc::new(OverlayService {
        state: Mutex::new(OverlayShared::default()),
        condvar: Condvar::new(),
        app,
    });

    if OVERLAY_SERVICE.set(service.clone()).is_err() {
        return;
    }

    #[cfg(target_os = "windows")]
    {
        let win_service = service.clone();
        std::thread::Builder::new()
            .name("fuckace-overlay-win32".to_string())
            .spawn(move || win32_window_thread(win_service))
            .expect("failed to spawn overlay win32 thread");

        let sampler_service = service;
        std::thread::Builder::new()
            .name("fuckace-overlay-sampler".to_string())
            .spawn(move || sampler_thread(sampler_service))
            .expect("failed to spawn overlay sampler thread");
    }
}

pub fn get_config() -> OverlayConfig {
    let Some(service) = OVERLAY_SERVICE.get() else {
        return OverlayConfig::default();
    };
    service
        .state
        .lock()
        .map(|guard| guard.config)
        .unwrap_or_default()
}

pub fn set_config(app: &AppHandle, enabled: bool, position: OverlayPosition) -> OverlayConfig {
    let next = OverlayConfig { enabled, position };
    if let Some(service) = OVERLAY_SERVICE.get() {
        let mut post_hwnd = None;
        let mut notify_sampler = false;
        if let Ok(mut guard) = service.state.lock() {
            let transition = guard.apply_config(next);
            notify_sampler = transition.notify_sampler;
            #[cfg(target_os = "windows")]
            if transition.immediate_window_refresh {
                post_hwnd = guard.hwnd;
            }
        }
        if notify_sampler {
            service.condvar.notify_all();
        }
        #[cfg(target_os = "windows")]
        if let Some(hwnd) = post_hwnd {
            post_refresh(hwnd);
        }
    }

    sync_tray_overlay_item(app, next.enabled);
    next
}

pub fn toggle_enabled(app: &AppHandle) -> OverlayConfig {
    let current = get_config();
    let updated = set_config(app, !current.enabled, current.position);
    let _ = app.emit("overlay://state-changed", &updated);
    updated
}

pub fn record_restricted_pids(pids: &[u32]) {
    let Some(service) = OVERLAY_SERVICE.get() else {
        return;
    };
    let mut post_hwnd = None;
    if let Ok(mut guard) = service.state.lock() {
        let should_refresh = guard.record_restricted(pids);
        #[cfg(target_os = "windows")]
        if should_refresh {
            post_hwnd = guard.hwnd;
        }
    }
    #[cfg(target_os = "windows")]
    if let Some(hwnd) = post_hwnd {
        post_refresh(hwnd);
    }
}

pub(crate) fn ingest_performance_snapshot(performances: &[crate::ProcessPerformance]) {
    let Some(service) = OVERLAY_SERVICE.get() else {
        return;
    };

    let now = Instant::now();
    let mut total_cpu = 0.0_f32;
    let mut total_mem_mb = 0.0_f64;
    let mut active_pids = Vec::with_capacity(performances.len());
    let mut io_inputs = Vec::with_capacity(performances.len());

    for proc_perf in performances {
        active_pids.push(proc_perf.pid);
        total_cpu += proc_perf.cpu_usage.max(0.0);
        total_mem_mb += proc_perf.memory_mb.max(0.0);
        io_inputs.push((
            proc_perf.pid,
            proc_perf
                .disk_total_read_bytes
                .saturating_add(proc_perf.disk_total_write_bytes),
        ));
    }

    let mut post_hwnd = None;
    if let Ok(mut guard) = service.state.lock() {
        let total_io_kb_s = guard.io_tracker.sample_total_kb_per_sec(&io_inputs, now);
        let sample = OverlaySample {
            cpu_percent: total_cpu,
            mem_mb: total_mem_mb,
            io_kb_per_sec: total_io_kb_s,
        };
        if guard.ingest_external_sample(active_pids, sample, now) {
            #[cfg(target_os = "windows")]
            {
                post_hwnd = guard.hwnd;
            }
        }
    }

    #[cfg(target_os = "windows")]
    if let Some(hwnd) = post_hwnd {
        post_refresh(hwnd);
    }
}

fn sync_tray_overlay_item(app: &AppHandle, enabled: bool) {
    if let Some(tray_state) = app.try_state::<crate::TrayMenuState>() {
        let _ = tray_state.overlay_item.set_checked(enabled);
    }
}

#[cfg(target_os = "windows")]
fn post_refresh(hwnd: SendHwnd) {
    unsafe {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
        let _ = PostMessageW(hwnd.0, WM_OVERLAY_REFRESH, WPARAM(0), LPARAM(0));
    }
}

#[cfg(target_os = "windows")]
fn sampler_thread(service: Arc<OverlayService>) {
    // 后台兜底采样器：平时主界面每 5 秒调用 get_process_performance 时已通过 ingest_performance_snapshot
    // 直接把同源数据推入悬浮窗（零重复扫描、波形与数值 100% 同源对齐）；
    // 仅当悬浮窗刚冷启动尚无历史，或主窗口收进托盘后被 Chromium 节流（距上次采样 >= 6.2 秒）时，
    // 按与 get_process_performance 完全一致的 200ms 瞬时口径接管采样。
    const FALLBACK_STALE_THRESHOLD: Duration = Duration::from_millis(6200);
    const CHECK_INTERVAL: Duration = Duration::from_secs(2);

    loop {
        let (gen_snapshot, needs_fallback_sample) = {
            let Ok(mut guard) = service.state.lock() else {
                return;
            };
            while !guard.config.enabled {
                guard = match service.condvar.wait(guard) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            let stale = guard.history.samples().is_empty()
                || guard
                    .last_sampled_at
                    .map_or(true, |last| Instant::now().duration_since(last) >= FALLBACK_STALE_THRESHOLD);
            (guard.generation, stale)
        };

        if needs_fallback_sample {
            let mut system = System::new();
            system.refresh_cpu_all();
            system.refresh_processes(ProcessesToUpdate::All, true);

            if let Ok(guard) = service.state.lock() {
                if guard.config.enabled && guard.generation == gen_snapshot {
                    let _ = service
                        .condvar
                        .wait_timeout(guard, Duration::from_millis(200));
                }
            }

            let still_active = service
                .state
                .lock()
                .map(|g| g.config.enabled && g.generation == gen_snapshot)
                .unwrap_or(false);
            if !still_active {
                continue;
            }

            system.refresh_processes(ProcessesToUpdate::All, true);
            let logical_cores = system.cpus().len().max(1) as f32;

            let mut total_cpu = 0.0_f32;
            let mut total_mem_mb = 0.0_f64;
            let mut active_pids = Vec::new();
            let mut io_inputs = Vec::new();

            for (pid, process) in system.processes() {
                let name = process.name().to_string_lossy().to_lowercase();
                if ACE_TARGETS.iter().any(|target| name.contains(target)) {
                    let raw_pid = pid.as_u32();
                    active_pids.push(raw_pid);
                    total_cpu += (process.cpu_usage() / logical_cores).max(0.0);
                    total_mem_mb += process.memory() as f64 / 1024.0 / 1024.0;
                    let disk = process.disk_usage();
                    io_inputs.push((
                        raw_pid,
                        disk.total_read_bytes.saturating_add(disk.total_written_bytes),
                    ));
                }
            }

            let now = Instant::now();
            let mut post_hwnd = None;
            if let Ok(mut guard) = service.state.lock() {
                // 二次确认等待 200ms 期间前端没有刚好推入新采样
                let still_stale = guard.history.samples().is_empty()
                    || guard
                        .last_sampled_at
                        .map_or(true, |last| now.duration_since(last) >= Duration::from_secs(4));
                if guard.config.enabled && guard.generation == gen_snapshot && still_stale {
                    let total_io_kb_s = guard.io_tracker.sample_total_kb_per_sec(&io_inputs, now);
                    let sample = OverlaySample {
                        cpu_percent: total_cpu,
                        mem_mb: total_mem_mb,
                        io_kb_per_sec: total_io_kb_s,
                    };
                    if guard.apply_sample(gen_snapshot, active_pids, sample) {
                        post_hwnd = guard.hwnd;
                    }
                }
            }

            if let Some(hwnd) = post_hwnd {
                post_refresh(hwnd);
            }
        }

        if let Ok(guard) = service.state.lock() {
            if guard.config.enabled && guard.generation == gen_snapshot {
                let _ = service.condvar.wait_timeout(guard, CHECK_INTERVAL);
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod win32_hud {
    use super::*;
    use core::ffi::c_void;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
        GetDC, ReleaseDC, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER,
        ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
        CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CALCRECT, DT_LEFT,
        DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE, FW_BOLD, HBITMAP, HDC,
        HFONT, HGDIOBJ, OUT_TT_PRECIS, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_NOREPEAT, MOD_SHIFT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, GetSystemMetrics,
        RegisterClassExW, SetWindowPos, ShowWindow, TranslateMessage, UpdateLayeredWindow, HMENU,
        HWND_TOPMOST, MSG, SM_CXSCREEN, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, ULW_ALPHA,
        WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_HOTKEY, WNDCLASSEXW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    const BASE_DPI: u32 = 96;
    const LOGICAL_WIDTH: i32 = 420;
    const LOGICAL_HEIGHT: i32 = 22;
    const LOGICAL_MARGIN: i32 = 10;

    fn wide_null(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct DibBuffer {
        dc: HDC,
        bmp: HBITMAP,
        old_bmp: HGDIOBJ,
        bits: *mut u32,
        width: usize,
        height: usize,
    }

    impl DibBuffer {
        unsafe fn new(width: usize, height: usize) -> Option<Self> {
            let dc = CreateCompatibleDC(HDC::default());
            if dc.is_invalid() {
                return None;
            }

            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // Top-down DIB，第 0 行在顶部
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };

            let mut bits_ptr: *mut c_void = core::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) else {
                let _ = DeleteDC(dc);
                return None;
            };
            if bmp.is_invalid() || bits_ptr.is_null() {
                if !bmp.is_invalid() {
                    let _ = DeleteObject(bmp);
                }
                let _ = DeleteDC(dc);
                return None;
            }

            let old_bmp = SelectObject(dc, bmp);
            Some(Self {
                dc,
                bmp,
                old_bmp,
                bits: bits_ptr as *mut u32,
                width,
                height,
            })
        }

        unsafe fn as_mut_slice(&mut self) -> &mut [u32] {
            core::slice::from_raw_parts_mut(self.bits, self.width * self.height)
        }
    }

    impl Drop for DibBuffer {
        fn drop(&mut self) {
            unsafe {
                let _ = SelectObject(self.dc, self.old_bmp);
                let _ = DeleteObject(self.bmp);
                let _ = DeleteDC(self.dc);
            }
        }
    }

    struct HudRenderer {
        dpi: u32,
        override_dpi: Option<u32>,
        layered_dib: Option<DibBuffer>,
        scratch_dib: Option<DibBuffer>,
        canvas: Option<BgraCanvas>,
        title_font: HFONT,
        mono_font: HFONT,
        mask_buf: Vec<u8>,
    }

    impl Default for HudRenderer {
        fn default() -> Self {
            Self {
                dpi: 0,
                override_dpi: None,
                layered_dib: None,
                scratch_dib: None,
                canvas: None,
                title_font: HFONT::default(),
                mono_font: HFONT::default(),
                mask_buf: Vec::new(),
            }
        }
    }

    impl HudRenderer {
        unsafe fn release_resources(&mut self) {
            self.layered_dib = None;
            self.scratch_dib = None;
            self.canvas = None;
            self.mask_buf.clear();
            self.mask_buf.shrink_to_fit();
            if !self.title_font.is_invalid() {
                let _ = DeleteObject(self.title_font);
                self.title_font = HFONT::default();
            }
            if !self.mono_font.is_invalid() {
                let _ = DeleteObject(self.mono_font);
                self.mono_font = HFONT::default();
            }
            self.dpi = 0;
        }

        unsafe fn ensure_resources(&mut self, dpi: u32) -> Option<(usize, usize, f32)> {
            let dpi = if dpi == 0 { BASE_DPI } else { dpi };
            let scale: f32 = (dpi as f32 / BASE_DPI as f32).clamp(1.0_f32, 3.0_f32);
            let width = ((LOGICAL_WIDTH as f32) * scale).round() as usize;
            let height = ((LOGICAL_HEIGHT as f32) * scale).round() as usize;
            let row_h = ((20.0_f32 * scale).round() as usize).max(16);

            let is_complete = |s: &Self| {
                resources_complete(
                    s.layered_dib
                        .as_ref()
                        .map_or(false, |d| d.width == width && d.height == height),
                    s.scratch_dib
                        .as_ref()
                        .map_or(false, |d| d.width == width && d.height == row_h),
                    s.canvas
                        .as_ref()
                        .map_or(false, |c| c.width == width && c.height == height),
                    !s.title_font.is_invalid(),
                    !s.mono_font.is_invalid(),
                )
            };

            let needs_rebuild = self.dpi != dpi || !is_complete(self);

            if needs_rebuild {
                self.release_resources();
                self.layered_dib = DibBuffer::new(width, height);
                self.scratch_dib = DibBuffer::new(width, row_h);
                self.canvas = Some(BgraCanvas::new(width, height));

                let mono_face = wide_null("Consolas");
                let font_px = (11.0_f32 * scale).round() as i32;

                // 统一使用纤细利落的等宽字体，告别中文字体的粗大臃肿感
                self.title_font = CreateFontW(
                    -font_px,
                    0,
                    0,
                    0,
                    FW_BOLD.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.0 as u32,
                    OUT_TT_PRECIS.0 as u32,
                    CLIP_DEFAULT_PRECIS.0 as u32,
                    ANTIALIASED_QUALITY.0 as u32,
                    (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                    PCWSTR(mono_face.as_ptr()),
                );
                self.mono_font = CreateFontW(
                    -font_px,
                    0,
                    0,
                    0,
                    500, // Medium 字重：清晰利落且不发胖
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.0 as u32,
                    OUT_TT_PRECIS.0 as u32,
                    CLIP_DEFAULT_PRECIS.0 as u32,
                    ANTIALIASED_QUALITY.0 as u32,
                    (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                    PCWSTR(mono_face.as_ptr()),
                );

                if is_complete(self) {
                    self.dpi = dpi;
                } else {
                    self.release_resources();
                    return None;
                }
            }

            Some((width, height, scale))
        }

        unsafe fn measure_text_width(&self, text: &str, font: HFONT) -> i32 {
            if text.is_empty() {
                return 0;
            }
            let Some(scratch) = self.scratch_dib.as_ref() else {
                return 0;
            };
            let old_font = SelectObject(scratch.dc, font);
            let mut utf16: Vec<u16> = text.encode_utf16().collect();
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let _ = DrawTextW(
                scratch.dc,
                &mut utf16,
                &mut rc,
                DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
            );
            let _ = SelectObject(scratch.dc, old_font);
            (rc.right - rc.left).max(0)
        }

        #[allow(clippy::too_many_arguments)]
        unsafe fn draw_outlined_text(
            &mut self,
            text: &str,
            font: HFONT,
            dst_x: i32,
            dst_y: i32,
            box_w: i32,
            box_h: i32,
            right_align: bool,
            fg_rgb: (u8, u8, u8),
            outline_radius: i32,
        ) {
            if box_w <= 0 || box_h <= 0 || text.is_empty() {
                return;
            }
            let Some(scratch) = self.scratch_dib.as_mut() else {
                return;
            };
            let w = (box_w as usize).min(scratch.width);
            let h = (box_h as usize).min(scratch.height);
            if w == 0 || h == 0 {
                return;
            }

            let scratch_stride = scratch.width;
            {
                let pixels = scratch.as_mut_slice();
                for row in 0..h {
                    let start = row * scratch_stride;
                    pixels[start..start + w].fill(0);
                }
            }

            let old_font = SelectObject(scratch.dc, font);
            let _ = SetBkMode(scratch.dc, TRANSPARENT);
            let _ = SetTextColor(scratch.dc, COLORREF(0x00FF_FFFF));

            let mut utf16: Vec<u16> = text.encode_utf16().collect();
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: w as i32,
                bottom: h as i32,
            };
            let align_flag = if right_align { DT_RIGHT } else { DT_LEFT };
            let _ = DrawTextW(
                scratch.dc,
                &mut utf16,
                &mut rc,
                align_flag | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
            let _ = SelectObject(scratch.dc, old_font);

            self.mask_buf.resize(w * h, 0);
            {
                let pixels = scratch.as_mut_slice();
                for row in 0..h {
                    let src_row = row * scratch_stride;
                    let dst_row = row * w;
                    for col in 0..w {
                        let px = pixels[src_row + col];
                        let r = ((px >> 16) & 0xFF) as u8;
                        let g = ((px >> 8) & 0xFF) as u8;
                        let b = (px & 0xFF) as u8;
                        self.mask_buf[dst_row + col] = r.max(g).max(b);
                    }
                }
            }

            if let Some(canvas) = self.canvas.as_mut() {
                canvas.composite_alpha_mask_with_outline(
                    dst_x,
                    dst_y,
                    w,
                    h,
                    &self.mask_buf,
                    fg_rgb,
                    outline_radius,
                );
            }
        }

        unsafe fn render_and_present(
            &mut self,
            hwnd: HWND,
            position: OverlayPosition,
            status: OverlayAceStatus,
            history: &OverlayHistory,
        ) {
            let target_dpi =
                resolve_effective_dpi(self.override_dpi, GetDpiForWindow(hwnd), GetDpiForSystem());
            let Some((canvas_w, canvas_h, scale)) = self.ensure_resources(target_dpi) else {
                return;
            };

            if let Some(canvas) = self.canvas.as_mut() {
                canvas.clear();
            }

            // 固定 1 物理像素柔和描边，避免高分屏下描边膨胀导致字体发胖臃肿
            let outline_r = 1;
            let title_font = self.title_font;
            let mono_font = self.mono_font;

            let sc = |v: i32| -> i32 { ((v as f32) * scale).round() as i32 };

            let latest = history.latest();
            let (cpu_text, cpu_color) = format_cpu(latest.cpu_percent);
            let (mem_text, mem_color) = format_mem(latest.mem_mb);
            let (io_text, io_color) = format_io(latest.io_kb_per_sec);

            let cpu_vals: Vec<f64> = history
                .samples()
                .iter()
                .map(|s| s.cpu_percent as f64)
                .collect();
            let io_vals: Vec<f64> = history.samples().iter().map(|s| s.io_kb_per_sec).collect();

            let dot_lead = sc(8); // 状态小圆点 + 间距
            let ace_text_w = self.measure_text_width(status.label(), title_font) + sc(1);

            let widths = InlineTextWidths {
                status_w: dot_lead + ace_text_w,
                cpu_label_w: self.measure_text_width("CPU", mono_font),
                cpu_val_w: self
                    .measure_text_width(&cpu_text, mono_font)
                    .max(self.measure_text_width("0.00%", mono_font)),
                mem_label_w: self.measure_text_width("MEM", mono_font),
                mem_val_w: self
                    .measure_text_width(&mem_text, mono_font)
                    .max(self.measure_text_width("999M", mono_font)),
                io_label_w: self.measure_text_width("IO", mono_font),
                io_val_w: self
                    .measure_text_width(&io_text, mono_font)
                    .max(self.measure_text_width("99K/s", mono_font)),
            };

            let pad = sc(3);
            let group_gap = sc(8);
            let inner_gap = sc(3);
            let spark_w = sc(38);
            let spark_h = sc(11);
            let row_y = sc(2);
            let row_h = sc(18);
            let spark_y = row_y + (row_h - spark_h) / 2;

            let layout = compute_inline_hud_layout(
                position,
                canvas_w as i32,
                pad,
                group_gap,
                inner_gap,
                spark_w,
                widths,
            );

            let label_rgb = (0xcb, 0xd5, 0xe1);

            // 左侧紧凑状态角标：发光小圆点 ● + ACE（绿=已优化，黄=未优化，灰=未运行）
            if let Some(canvas) = self.canvas.as_mut() {
                let dot_cx = layout.status_x as f32 + 2.5 * scale;
                let dot_cy = (row_y + row_h / 2) as f32 + 0.5;
                canvas.draw_status_dot(dot_cx, dot_cy, 2.2 * scale, status.color_rgb(), scale);
            }
            self.draw_outlined_text(
                status.label(),
                title_font,
                layout.status_x + dot_lead,
                row_y,
                ace_text_w,
                row_h,
                false,
                status.color_rgb(),
                outline_r,
            );

            // CPU 组（数值紧贴标签左对齐，消除中间空白洞）
            self.draw_outlined_text(
                "CPU",
                mono_font,
                layout.cpu_label_x,
                row_y,
                widths.cpu_label_w + sc(1),
                row_h,
                false,
                label_rgb,
                outline_r,
            );
            self.draw_outlined_text(
                &cpu_text,
                mono_font,
                layout.cpu_val_x,
                row_y,
                widths.cpu_val_w + sc(1),
                row_h,
                false,
                cpu_color,
                outline_r,
            );
            if let Some(canvas) = self.canvas.as_mut() {
                canvas.draw_sparkline(
                    layout.cpu_spark_x,
                    spark_y,
                    spark_w,
                    spark_h,
                    &cpu_vals,
                    history.cpu_axis_max(),
                    cpu_color,
                    scale,
                );
            }

            // MEM 组
            self.draw_outlined_text(
                "MEM",
                mono_font,
                layout.mem_label_x,
                row_y,
                widths.mem_label_w + sc(1),
                row_h,
                false,
                label_rgb,
                outline_r,
            );
            self.draw_outlined_text(
                &mem_text,
                mono_font,
                layout.mem_val_x,
                row_y,
                widths.mem_val_w + sc(1),
                row_h,
                false,
                mem_color,
                outline_r,
            );

            // IO 组
            self.draw_outlined_text(
                "IO",
                mono_font,
                layout.io_label_x,
                row_y,
                widths.io_label_w + sc(1),
                row_h,
                false,
                label_rgb,
                outline_r,
            );
            self.draw_outlined_text(
                &io_text,
                mono_font,
                layout.io_val_x,
                row_y,
                widths.io_val_w + sc(1),
                row_h,
                false,
                io_color,
                outline_r,
            );
            if let Some(canvas) = self.canvas.as_mut() {
                canvas.draw_sparkline(
                    layout.io_spark_x,
                    spark_y,
                    spark_w,
                    spark_h,
                    &io_vals,
                    history.io_axis_max(),
                    io_color,
                    scale,
                );
            }

            let (Some(layered), Some(canvas)) = (self.layered_dib.as_mut(), self.canvas.as_ref())
            else {
                return;
            };
            layered.as_mut_slice().copy_from_slice(&canvas.pixels);

            let screen_w = GetSystemMetrics(SM_CXSCREEN);
            let margin = sc(LOGICAL_MARGIN);
            let (win_x, win_y) =
                compute_overlay_origin(position, screen_w, canvas_w as i32, margin);

            let pt_dst = POINT { x: win_x, y: win_y };
            let win_size = SIZE {
                cx: canvas_w as i32,
                cy: canvas_h as i32,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            let screen_dc = GetDC(HWND::default());
            let _ = UpdateLayeredWindow(
                hwnd,
                screen_dc,
                Some(&pt_dst),
                Some(&win_size),
                layered.dc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            if !screen_dc.is_invalid() {
                let _ = ReleaseDC(HWND::default(), screen_dc);
            }

            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                win_x,
                win_y,
                canvas_w as i32,
                canvas_h as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    impl Drop for HudRenderer {
        fn drop(&mut self) {
            unsafe {
                self.release_resources();
            }
        }
    }

    unsafe extern "system" fn overlay_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_DESTROY => LRESULT(0),
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub fn run_window_loop(service: Arc<OverlayService>) {
        unsafe {
            let Ok(hmodule) = GetModuleHandleW(None) else {
                eprintln!("[悬浮窗] GetModuleHandleW 失败");
                return;
            };
            let hinstance = HINSTANCE(hmodule.0);
            let class_name = wide_null("FuckAceOverlayHudWindow");
            let window_title = wide_null("FuckACE Overlay");

            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(overlay_wnd_proc),
                hInstance: hinstance,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);

            let ex_style = WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE;

            let Ok(hwnd) = CreateWindowExW(
                ex_style,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(window_title.as_ptr()),
                WS_POPUP,
                0,
                0,
                1,
                1,
                HWND::default(),
                HMENU::default(),
                hinstance,
                None,
            ) else {
                eprintln!("[悬浮窗] CreateWindowExW 创建失败");
                return;
            };

            if let Err(err) = RegisterHotKey(
                hwnd,
                HOTKEY_ID_TOGGLE,
                MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
                VK_O_KEY,
            ) {
                eprintln!("[悬浮窗] 全局快捷键 Alt+Shift+O 已被其他程序占用，热键降级不可用: {err}");
            }

            let mut need_initial_refresh = false;
            if let Ok(mut guard) = service.state.lock() {
                guard.hwnd = Some(SendHwnd(hwnd));
                need_initial_refresh =
                    guard.config.enabled && !guard.history.samples().is_empty();
            }
            if need_initial_refresh {
                post_refresh(SendHwnd(hwnd));
            }

            let mut renderer = HudRenderer::default();
            let mut msg = MSG::default();

            while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {
                if msg.message == WM_HOTKEY && msg.wParam.0 as i32 == HOTKEY_ID_TOGGLE {
                    let _ = toggle_enabled(&service.app);
                    continue;
                }

                if msg.message == WM_DPICHANGED {
                    let hiword_dpi = ((msg.wParam.0 >> 16) & 0xFFFF) as u32;
                    if hiword_dpi > 0 {
                        renderer.override_dpi = Some(hiword_dpi);
                    }
                }

                if msg.message == WM_OVERLAY_REFRESH
                    || msg.message == WM_DISPLAYCHANGE
                    || msg.message == WM_DPICHANGED
                {
                    let snapshot = service.state.lock().ok().map(|guard| {
                        (
                            guard.config,
                            guard.status,
                            guard.history.clone(),
                        )
                    });

                    if let Some((cfg, status, history)) = snapshot {
                        if cfg.enabled {
                            renderer.render_and_present(hwnd, cfg.position, status, &history);
                        } else {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                            renderer.release_resources();
                        }
                    }
                    continue;
                }

                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let _ = UnregisterHotKey(hwnd, HOTKEY_ID_TOGGLE);
        }
    }
}

#[cfg(target_os = "windows")]
fn win32_window_thread(service: Arc<OverlayService>) {
    win32_hud::run_window_loop(service);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_restricted_preserves_pids_before_enable_and_between_sampler_ticks() {
        let mut shared = OverlayShared::default();
        // 场景1：未开启悬浮窗时先点击“执行优化”（此时 sampler 未运行，active_pids 为空）
        shared.record_restricted(&[1001, 1002]);
        let _ = shared.apply_config(OverlayConfig {
            enabled: true,
            position: OverlayPosition::TopLeft,
        });
        let gen = shared.generation;
        assert!(shared.apply_sample(gen, vec![1001, 1002], OverlaySample::default()));
        assert_eq!(
            shared.status,
            OverlayAceStatus::Restricted,
            "先优化再开悬浮窗必须识别为已优化"
        );

        // 场景2：悬浮窗开启期间新拉起 SGuard64(2002)，在两次 2s 采样间隔之间完成了自动优化
        shared.record_restricted(&[1001, 1002, 2002]);
        assert!(shared.apply_sample(gen, vec![1001, 1002, 2002], OverlaySample::default()));
        assert_eq!(
            shared.status,
            OverlayAceStatus::Restricted,
            "两次采样之间新优化的 PID 不得被旧 active_pids 误删"
        );
    }

    #[test]
    fn apply_config_preserves_shared_main_chart_history_and_shows_immediately_when_warm() {
        let mut shared = OverlayShared::default();
        // 主界面已在后台持续采样积累了波形数据（即使悬浮窗尚未开启）
        shared.record_restricted(&[500]);
        shared.ingest_external_sample(
            vec![500],
            OverlaySample {
                cpu_percent: 0.42,
                mem_mb: 131.0,
                io_kb_per_sec: 35.0,
            },
            Instant::now(),
        );
        assert_eq!(shared.history.samples().len(), 1);
        assert_eq!(shared.status, OverlayAceStatus::Restricted);

        // 此时打开悬浮窗：不得清空已有历史曲线，且应立刻刷新显示现有波形
        let t_open = shared.apply_config(OverlayConfig {
            enabled: true,
            position: OverlayPosition::TopRight,
        });
        assert_eq!(
            shared.history.samples().len(),
            1,
            "开启悬浮窗时必须保留主界面已采集的历史波形，保证与主图一致"
        );
        assert!(t_open.notify_sampler);
        assert!(t_open.immediate_window_refresh);

        // 关闭悬浮窗：立刻通知隐藏并唤醒后台回退线程挂起
        let t_close = shared.apply_config(OverlayConfig {
            enabled: false,
            position: OverlayPosition::TopRight,
        });
        assert!(t_close.notify_sampler);
        assert!(t_close.immediate_window_refresh);
    }

    #[test]
    fn dpi_and_resource_completeness_helpers_guard_runtime_scaling_and_partial_failures() {
        assert_eq!(resolve_effective_dpi(Some(144), 120, 96), 144);
        assert_eq!(resolve_effective_dpi(None, 120, 96), 120);
        assert_eq!(resolve_effective_dpi(None, 0, 96), 96);
        assert_eq!(resolve_effective_dpi(None, 0, 0), 96);

        assert!(resources_complete(true, true, true, true, true));
        assert!(!resources_complete(true, false, true, true, true));
        assert!(!resources_complete(true, true, true, false, true));
    }
}
