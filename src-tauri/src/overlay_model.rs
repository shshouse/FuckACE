use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

pub const OVERLAY_HISTORY_LEN: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OverlayPosition {
    #[serde(rename = "top-left")]
    TopLeft,
    #[serde(rename = "top-right")]
    TopRight,
}

impl Default for OverlayPosition {
    fn default() -> Self {
        Self::TopLeft
    }
}

impl OverlayPosition {
    pub fn from_str_lossy(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "top-right" => Self::TopRight,
            _ => Self::TopLeft,
        }
    }

    #[allow(dead_code)]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TopLeft => "top-left",
            Self::TopRight => "top-right",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayConfig {
    pub enabled: bool,
    pub position: OverlayPosition,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            position: OverlayPosition::TopLeft,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayAceStatus {
    NotRunning,
    Restricted,
    Unrestricted,
}

impl OverlayAceStatus {
    pub fn label(&self) -> &'static str {
        "FuckACE"
    }

    pub fn color_rgb(&self) -> (u8, u8, u8) {
        match self {
            Self::NotRunning => (0x94, 0xa3, 0xb8),
            Self::Restricted => (0x34, 0xd3, 0x99),
            Self::Unrestricted => (0xfb, 0xbf, 0x24),
        }
    }
}

pub fn sync_and_resolve_status(
    active_pids: &[u32],
    restricted_pids: &mut HashSet<u32>,
) -> OverlayAceStatus {
    restricted_pids.retain(|pid| active_pids.contains(pid));
    if active_pids.is_empty() {
        return OverlayAceStatus::NotRunning;
    }
    if active_pids.iter().all(|pid| restricted_pids.contains(pid)) {
        OverlayAceStatus::Restricted
    } else {
        OverlayAceStatus::Unrestricted
    }
}

/// 将进程名（兼容不同大小写、带不带 `.exe` 或路径、64位/32位/无后缀变体）归类为 4 个标准槽位：
/// 0 = SGuard, 1 = SGuardSvc, 2 = ACE-Tray, 3 = ACE-Service；避免误匹配 SGuardUpdate 等更新进程。
pub fn classify_ace_process_slot(raw_name: &str) -> Option<usize> {
    let file_name = raw_name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(raw_name)
        .trim()
        .to_ascii_lowercase();
    let stem = file_name.strip_suffix(".exe").unwrap_or(&file_name);

    match stem {
        "sguard64" | "sguard32" | "sguard" => Some(0),
        "sguardsvc64" | "sguardsvc32" | "sguardsvc" => Some(1),
        "ace-tray" => Some(2),
        "ace-service64" | "ace-service32" | "ace-service" | "aceservice" => Some(3),
        _ => None,
    }
}

#[derive(Debug, Default)]
pub struct IoTracker {
    samples: HashMap<u32, (u64, Instant)>,
}

impl IoTracker {
    pub fn new() -> Self {
        Self {
            samples: HashMap::new(),
        }
    }

    pub fn sample_total_kb_per_sec(&mut self, processes: &[(u32, u64)], now: Instant) -> f64 {
        let active: HashSet<u32> = processes.iter().map(|(pid, _)| *pid).collect();
        self.samples.retain(|pid, _| active.contains(pid));

        let mut total_kb_s = 0.0;
        for &(pid, total_bytes) in processes {
            if let Some(&(prev_bytes, prev_time)) = self.samples.get(&pid) {
                if total_bytes >= prev_bytes && now > prev_time {
                    let elapsed = now.duration_since(prev_time).as_secs_f64();
                    if elapsed > 0.0 {
                        let delta_bytes = (total_bytes - prev_bytes) as f64;
                        total_kb_s += delta_bytes / 1024.0 / elapsed;
                    }
                }
            }
            self.samples.insert(pid, (total_bytes, now));
        }

        total_kb_s
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct OverlaySample {
    pub cpu_percent: f32,
    pub mem_mb: f64,
    pub io_kb_per_sec: f64,
}

#[derive(Debug, Clone)]
pub struct OverlayHistory {
    buf: VecDeque<OverlaySample>,
}

impl Default for OverlayHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl OverlayHistory {
    pub fn new() -> Self {
        Self {
            buf: VecDeque::with_capacity(OVERLAY_HISTORY_LEN),
        }
    }

    pub fn push(&mut self, sample: OverlaySample) {
        if self.buf.len() >= OVERLAY_HISTORY_LEN {
            self.buf.pop_front();
        }
        self.buf.push_back(sample);
    }

    pub fn samples(&self) -> &VecDeque<OverlaySample> {
        &self.buf
    }

    pub fn latest(&self) -> OverlaySample {
        self.buf.back().copied().unwrap_or_default()
    }

    pub fn cpu_axis_max(&self) -> f64 {
        let peak = self
            .buf
            .iter()
            .map(|s| s.cpu_percent as f64)
            .fold(0.0_f64, f64::max);
        (peak * 1.15).max(0.2)
    }

    #[allow(dead_code)]
    pub fn mem_axis_max(&self) -> f64 {
        let peak = self.buf.iter().map(|s| s.mem_mb).fold(0.0_f64, f64::max);
        (peak * 1.2).max(500.0)
    }

    pub fn io_axis_max(&self) -> f64 {
        let peak = self
            .buf
            .iter()
            .map(|s| s.io_kb_per_sec)
            .fold(0.0_f64, f64::max);
        (peak * 1.15).max(10.0)
    }
}

pub fn format_cpu(cpu_percent: f32) -> (String, (u8, u8, u8)) {
    let clamped = cpu_percent.max(0.0);
    let color = if clamped > 5.0 {
        (0xff, 0x6b, 0x6b)
    } else {
        (0x4a, 0xde, 0x80)
    };
    let text = if (0.005..1.0).contains(&clamped) {
        format!("{clamped:.2}%")
    } else {
        format!("{clamped:.1}%")
    };
    (text, color)
}

pub fn format_mem(mem_mb: f64) -> (String, (u8, u8, u8)) {
    let clamped = mem_mb.max(0.0);
    (format!("{clamped:.0}M"), (0x7d, 0xd3, 0xfc))
}

pub fn format_io(kb_per_sec: f64) -> (String, (u8, u8, u8)) {
    let clamped = kb_per_sec.max(0.0);
    if clamped >= 1024.0 {
        (format!("{:.1}M/s", clamped / 1024.0), (0xfb, 0x92, 0x3c))
    } else {
        (format!("{clamped:.0}K/s"), (0x38, 0xbd, 0xf8))
    }
}

#[derive(Debug, Clone)]
pub struct BgraCanvas {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

impl BgraCanvas {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![0u32; width * height],
        }
    }

    pub fn clear(&mut self) {
        self.pixels.fill(0);
    }

    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, rgb: (u8, u8, u8), alpha: u8) {
        if alpha == 0 || x < 0 || y < 0 {
            return;
        }
        let (ux, uy) = (x as usize, y as usize);
        if ux >= self.width || uy >= self.height {
            return;
        }

        let idx = uy * self.width + ux;
        let dst = self.pixels[idx];
        let sa = alpha as u32;
        let sr_p = (rgb.0 as u32 * sa + 127) / 255;
        let sg_p = (rgb.1 as u32 * sa + 127) / 255;
        let sb_p = (rgb.2 as u32 * sa + 127) / 255;

        if dst == 0 || sa == 255 {
            let out_a = sa;
            let out_r = sr_p.min(out_a);
            let out_g = sg_p.min(out_a);
            let out_b = sb_p.min(out_a);
            self.pixels[idx] = (out_a << 24) | (out_r << 16) | (out_g << 8) | out_b;
            return;
        }

        let db = dst & 0xFF;
        let dg = (dst >> 8) & 0xFF;
        let dr = (dst >> 16) & 0xFF;
        let da = (dst >> 24) & 0xFF;
        let inv_sa = 255 - sa;

        let out_a = (sa + (da * inv_sa + 127) / 255).min(255);
        let out_r = (sr_p + (dr * inv_sa + 127) / 255).min(out_a);
        let out_g = (sg_p + (dg * inv_sa + 127) / 255).min(out_a);
        let out_b = (sb_p + (db * inv_sa + 127) / 255).min(out_a);

        self.pixels[idx] = (out_a << 24) | (out_r << 16) | (out_g << 8) | out_b;
    }

    pub fn composite_alpha_mask_with_outline(
        &mut self,
        dst_x: i32,
        dst_y: i32,
        mask_w: usize,
        mask_h: usize,
        mask: &[u8],
        fg_rgb: (u8, u8, u8),
        outline_radius: i32,
    ) {
        if mask_w == 0 || mask_h == 0 || mask.len() < mask_w * mask_h {
            return;
        }
        let r = outline_radius.max(1);
        let r_sq = r * r;
        let shadow_drop = 1;

        let sample_mask = |sx: i32, sy: i32| -> u8 {
            if sx < 0 || sy < 0 || sx >= mask_w as i32 || sy >= mask_h as i32 {
                0
            } else {
                mask[sy as usize * mask_w + sx as usize]
            }
        };

        // Pass 1: 黑色外描边 + 1px 下偏移暗影
        for my in -r..(mask_h as i32 + r + shadow_drop) {
            for mx in -r..(mask_w as i32 + r) {
                let mut max_cov = 0u8;
                for dy in -r..=r {
                    for dx in -r..=r {
                        if dx * dx + dy * dy <= r_sq {
                            max_cov = max_cov.max(sample_mask(mx + dx, my + dy));
                            if max_cov == 255 {
                                break;
                            }
                        }
                    }
                    if max_cov == 255 {
                        break;
                    }
                }
                if max_cov < 255 {
                    let drop_cov = sample_mask(mx, my - shadow_drop);
                    max_cov = max_cov.max(drop_cov);
                }
                if max_cov > 0 {
                    let outline_alpha = ((max_cov as u32 * 205 + 127) / 255) as u8;
                    self.blend_pixel(dst_x + mx, dst_y + my, (0, 0, 0), outline_alpha);
                }
            }
        }

        // Pass 2: 彩色前景字形
        for my in 0..(mask_h as i32) {
            for mx in 0..(mask_w as i32) {
                let cov = sample_mask(mx, my);
                if cov > 0 {
                    self.blend_pixel(dst_x + mx, dst_y + my, fg_rgb, cov);
                }
            }
        }
    }

    pub fn draw_status_dot(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        fg_rgb: (u8, u8, u8),
        scale: f32,
    ) {
        let scale = scale.max(1.0);
        let out_r = radius + 0.9 * scale;
        let pad = out_r.ceil() as i32 + 2;
        let min_x = (cx.floor() as i32) - pad;
        let max_x = (cx.ceil() as i32) + pad;
        let min_y = (cy.floor() as i32) - pad;
        let max_y = (cy.ceil() as i32) + pad;

        for py in min_y..=max_y {
            for px in min_x..=max_x {
                let dx = (px as f32 + 0.5) - cx;
                let dy = (py as f32 + 0.5) - cy;
                let dist = (dx * dx + dy * dy).sqrt();

                if dist < out_r + 0.6 {
                    let cov = ((out_r + 0.6 - dist).clamp(0.0, 1.0) * 205.0) as u8;
                    if cov > 0 {
                        self.blend_pixel(px, py, (0, 0, 0), cov);
                    }
                }
                if dist < radius + 0.55 {
                    let cov = ((radius + 0.55 - dist).clamp(0.0, 1.0) * 255.0) as u8;
                    if cov > 0 {
                        self.blend_pixel(px, py, fg_rgb, cov);
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_sparkline(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        values: &[f64],
        max_val: f64,
        stroke_rgb: (u8, u8, u8),
        scale: f32,
    ) {
        if w < 4 || h < 4 {
            return;
        }
        let scale = scale.max(1.0);
        let base_y = y + h - 2;
        let dash = (2.0 * scale).round().max(2.0) as i32;

        // 底部淡虚线基线（先黑影后淡白）
        for dx in 0..w {
            if (dx / dash) % 2 == 0 {
                self.blend_pixel(x + dx, base_y + 1, (0, 0, 0), 140);
                self.blend_pixel(x + dx, base_y, (255, 255, 255), 75);
            }
        }

        if values.is_empty() {
            return;
        }

        let safe_max = max_val.max(0.001);
        let left_x = x as f32 + 1.0;
        let usable_w = (w as f32 - 2.0).max(1.0);
        let top_y = y as f32 + 1.5;
        let usable_h = (h as f32 - 3.5).max(1.0);

        let map_y = |v: f64| -> f32 {
            let ratio = (v.clamp(0.0, safe_max) / safe_max) as f32;
            top_y + usable_h * (1.0 - ratio)
        };

        let pts: Vec<(f32, f32)> = if values.len() == 1 {
            let py = map_y(values[0]);
            vec![(left_x, py), (left_x + usable_w, py)]
        } else {
            let slots = OVERLAY_HISTORY_LEN.max(values.len());
            let offset = slots - values.len();
            let denom = (slots - 1).max(1) as f32;
            values
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    let px = left_x + ((offset + i) as f32 / denom) * usable_w;
                    (px, map_y(v))
                })
                .collect()
        };

        let fg_radius = 0.70 * scale;
        let outline_radius = 1.45 * scale;
        let pad = (outline_radius.ceil() as i32) + 2;

        let min_dist_to_polyline = |px: f32, py: f32| -> f32 {
            let mut best = f32::MAX;
            for seg in pts.windows(2) {
                let d = point_to_segment_dist(px, py, seg[0].0, seg[0].1, seg[1].0, seg[1].1);
                if d < best {
                    best = d;
                }
            }
            best
        };

        // 单像素按最小线段距离一次合成，避免折线拐点重复叠加产生黑疙瘩
        for py in (y - pad)..=(y + h + pad) {
            for px in (x - pad)..=(x + w + pad) {
                let fpx = px as f32 + 0.5;
                let fpy = py as f32 + 0.5;

                let d_outline = min_dist_to_polyline(fpx, fpy)
                    .min(min_dist_to_polyline(fpx, fpy - 0.8 * scale));
                if d_outline < outline_radius + 0.7 {
                    let cov = ((outline_radius + 0.7 - d_outline).clamp(0.0, 1.0) * 230.0) as u8;
                    if cov > 0 {
                        self.blend_pixel(px, py, (0, 0, 0), cov);
                    }
                }

                let d_fg = min_dist_to_polyline(fpx, fpy);
                if d_fg < fg_radius + 0.6 {
                    let cov = ((fg_radius + 0.6 - d_fg).clamp(0.0, 1.0) * 255.0) as u8;
                    if cov > 0 {
                        self.blend_pixel(px, py, stroke_rgb, cov);
                    }
                }
            }
        }
    }
}

pub fn compute_overlay_origin(
    position: OverlayPosition,
    screen_width: i32,
    canvas_width: i32,
    margin: i32,
) -> (i32, i32) {
    let y = margin.max(0);
    let x = match position {
        OverlayPosition::TopLeft => margin.max(0),
        OverlayPosition::TopRight => (screen_width - canvas_width - margin).max(0),
    };
    (x, y)
}

#[derive(Debug, Clone, Copy)]
pub struct InlineTextWidths {
    pub status_w: i32,
    pub cpu_label_w: i32,
    pub cpu_val_w: i32,
    pub mem_label_w: i32,
    pub mem_val_w: i32,
    pub io_label_w: i32,
    pub io_val_w: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineHudLayout {
    pub status_x: i32,
    pub cpu_label_x: i32,
    pub cpu_val_x: i32,
    pub cpu_spark_x: i32,
    pub mem_label_x: i32,
    pub mem_val_x: i32,
    pub io_label_x: i32,
    pub io_val_x: i32,
    pub io_spark_x: i32,
    pub total_content_w: i32,
}

pub fn compute_inline_hud_layout(
    position: OverlayPosition,
    canvas_w: i32,
    pad: i32,
    group_gap: i32,
    inner_gap: i32,
    spark_w: i32,
    w: InlineTextWidths,
) -> InlineHudLayout {
    let cpu_group_w = w.cpu_label_w + inner_gap + w.cpu_val_w + inner_gap + spark_w;
    let mem_group_w = w.mem_label_w + inner_gap + w.mem_val_w;
    let io_group_w = w.io_label_w + inner_gap + w.io_val_w + inner_gap + spark_w;
    let total_content_w =
        w.status_w + group_gap + cpu_group_w + group_gap + mem_group_w + group_gap + io_group_w;

    let start_x = match position {
        OverlayPosition::TopLeft => pad,
        OverlayPosition::TopRight => (canvas_w - pad - total_content_w).max(pad),
    };

    let status_x = start_x;
    let cpu_label_x = status_x + w.status_w + group_gap;
    let cpu_val_x = cpu_label_x + w.cpu_label_w + inner_gap;
    let cpu_spark_x = cpu_val_x + w.cpu_val_w + inner_gap;

    let mem_label_x = cpu_spark_x + spark_w + group_gap;
    let mem_val_x = mem_label_x + w.mem_label_w + inner_gap;

    let io_label_x = mem_val_x + w.mem_val_w + group_gap;
    let io_val_x = io_label_x + w.io_label_w + inner_gap;
    let io_spark_x = io_val_x + w.io_val_w + inner_gap;

    InlineHudLayout {
        status_x,
        cpu_label_x,
        cpu_val_x,
        cpu_spark_x,
        mem_label_x,
        mem_val_x,
        io_label_x,
        io_val_x,
        io_spark_x,
        total_content_w,
    }
}

#[inline]
fn point_to_segment_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let len_sq = abx * abx + aby * aby;
    if len_sq <= 1e-6 {
        return ((px - ax) * (px - ax) + (py - ay) * (py - ay)).sqrt();
    }
    let t = (((px - ax) * abx + (py - ay) * aby) / len_sq).clamp(0.0, 1.0);
    let cx = ax + t * abx;
    let cy = ay + t * aby;
    ((px - cx) * (px - cx) + (py - cy) * (py - cy)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::time::{Duration, Instant};

    #[test]
    fn io_tracker_handles_counter_reset_and_exited_pids() {
        let mut tracker = IoTracker::new();
        let t0 = Instant::now();
        assert_eq!(tracker.sample_total_kb_per_sec(&[(100, 10_240)], t0), 0.0);

        // 2 秒新增 20480 字节 = 10.0 KB/s
        let t1 = t0 + Duration::from_secs(2);
        let rate = tracker.sample_total_kb_per_sec(&[(100, 30_720)], t1);
        assert!((rate - 10.0).abs() < 0.05);

        // PID 100 计数器复位变小 -> 不得下溢，当次记 0
        let t2 = t1 + Duration::from_secs(2);
        assert_eq!(tracker.sample_total_kb_per_sec(&[(100, 1024)], t2), 0.0);

        // PID 100 退出后重新出现 -> 重新建立基线，记 0
        let t3 = t2 + Duration::from_secs(2);
        assert_eq!(tracker.sample_total_kb_per_sec(&[], t3), 0.0);
        let t4 = t3 + Duration::from_secs(2);
        assert_eq!(tracker.sample_total_kb_per_sec(&[(100, 50_000)], t4), 0.0);
    }

    #[test]
    fn status_requires_all_active_ace_pids_restricted_and_prunes_dead_pids() {
        let mut restricted: HashSet<u32> = [10, 20].into_iter().collect();
        assert_eq!(
            sync_and_resolve_status(&[], &mut restricted),
            OverlayAceStatus::NotRunning
        );
        // 进程退出后旧 PID 已被清理，若操作系统复用 PID 10 给新进程，必须视为未优化
        assert!(restricted.is_empty());
        assert_eq!(
            sync_and_resolve_status(&[10], &mut restricted),
            OverlayAceStatus::Unrestricted
        );

        restricted.insert(10);
        assert_eq!(
            sync_and_resolve_status(&[10], &mut restricted),
            OverlayAceStatus::Restricted
        );
        // 新拉起未优化的 SGuard64 (PID 30) -> 整体变为未优化
        assert_eq!(
            sync_and_resolve_status(&[10, 30], &mut restricted),
            OverlayAceStatus::Unrestricted
        );
    }

    #[test]
    fn position_parsing_and_formatting_match_spec_thresholds() {
        assert_eq!(
            OverlayPosition::from_str_lossy("top-right"),
            OverlayPosition::TopRight
        );
        assert_eq!(
            OverlayPosition::from_str_lossy("invalid"),
            OverlayPosition::TopLeft
        );
        assert_eq!(OverlayPosition::TopLeft.as_str(), "top-left");
        assert_eq!(OverlayPosition::TopRight.as_str(), "top-right");

        let (cpu_sub1, c0) = format_cpu(0.04);
        assert_eq!(cpu_sub1, "0.04%");
        assert_eq!(c0, (0x4a, 0xde, 0x80));
        let (cpu_ok, c1) = format_cpu(1.34);
        assert_eq!(cpu_ok, "1.3%");
        assert_eq!(c1, (0x4a, 0xde, 0x80));
        let (_, c2) = format_cpu(5.1);
        assert_eq!(c2, (0xff, 0x6b, 0x6b));

        let (mem_txt, mc) = format_mem(184.4);
        assert_eq!(mem_txt, "184M");
        assert_eq!(mc, (0x7d, 0xd3, 0xfc));

        let (io_low, ic1) = format_io(512.4);
        assert_eq!(io_low, "512K/s");
        assert_eq!(ic1, (0x38, 0xbd, 0xf8));
        let (io_high, ic2) = format_io(2048.0);
        assert_eq!(io_high, "2.0M/s");
        assert_eq!(ic2, (0xfb, 0x92, 0x3c));

        assert_eq!(OverlayAceStatus::Restricted.label(), "FuckACE");
    }

    #[test]
    fn history_ring_buffer_caps_at_60_and_auto_scales_small_spikes_like_main_chart() {
        let mut small_hist = OverlayHistory::new();
        small_hist.push(OverlaySample {
            cpu_percent: 0.25,
            mem_mb: 131.0,
            io_kb_per_sec: 40.0,
        });
        // 小脉冲不能被 15% / 4096KB 硬上限压成死直线，应自动缩放到峰值 ~1.15 倍
        assert!(
            small_hist.cpu_axis_max() < 0.5,
            "0.25% 峰值的 Y 轴上限应自动贴近峰值，实际为 {}",
            small_hist.cpu_axis_max()
        );
        assert!(
            small_hist.io_axis_max() < 60.0,
            "40 KB/s 峰值的 Y 轴上限应自动贴近峰值，实际为 {}",
            small_hist.io_axis_max()
        );

        let mut hist = OverlayHistory::new();
        for i in 0..70 {
            hist.push(OverlaySample {
                cpu_percent: i as f32,
                mem_mb: 200.0 + (i as f64) * 20.0,
                io_kb_per_sec: (i as f64) * 200.0,
            });
        }
        assert_eq!(hist.samples().len(), 60);
        assert_eq!(OVERLAY_HISTORY_LEN, 60);
        assert!(hist.cpu_axis_max() >= 69.0);
        assert!(hist.io_axis_max() >= 69.0 * 200.0);
    }

    #[test]
    fn canvas_enforces_premultiplied_alpha_and_transparent_background() {
        let mut canvas = BgraCanvas::new(80, 30);
        assert_eq!(canvas.pixels[0], 0);

        let mask = [0u8, 128, 0, 128, 255, 128, 0, 128, 0];
        canvas.composite_alpha_mask_with_outline(10, 10, 3, 3, &mask, (0x4a, 0xde, 0x80), 1);
        canvas.draw_sparkline(
            20,
            5,
            50,
            14,
            &[0.2, 4.5, 12.0, 1.0],
            15.0,
            (0xff, 0x6b, 0x6b),
            1.0,
        );

        canvas.draw_status_dot(6.0, 12.0, 2.5, (0x34, 0xd3, 0x99), 1.0);

        assert_eq!(canvas.pixels[0], 0, "未触及的背景像素必须 100% 透明");
        let mut non_zero = 0;
        for &px in &canvas.pixels {
            let b = (px & 0xFF) as u8;
            let g = ((px >> 8) & 0xFF) as u8;
            let r = ((px >> 16) & 0xFF) as u8;
            let a = ((px >> 24) & 0xFF) as u8;
            assert!(
                b <= a && g <= a && r <= a,
                "违反预乘 Alpha 约束: argb={px:#010x}"
            );
            if a > 0 {
                non_zero += 1;
            }
        }
        assert!(non_zero > 20);
    }

    #[test]
    fn overlay_origin_places_window_in_top_left_or_top_right_with_dpi_margin() {
        assert_eq!(
            compute_overlay_origin(OverlayPosition::TopLeft, 2560, 232, 16),
            (16, 16)
        );
        assert_eq!(
            compute_overlay_origin(OverlayPosition::TopRight, 2560, 232, 16),
            (2560 - 232 - 16, 16)
        );
        // 极端小分辨率下也不出现负坐标
        assert_eq!(
            compute_overlay_origin(OverlayPosition::TopRight, 200, 232, 16),
            (0, 16)
        );
    }

    #[test]
    fn inline_layout_pins_edges_and_prevents_sparkline_jitter() {
        let base_metrics = InlineTextWidths {
            status_w: 84,
            cpu_label_w: 24,
            cpu_val_w: 36,
            mem_label_w: 26,
            mem_val_w: 42,
            io_label_w: 16,
            io_val_w: 58,
        };
        let left_a = compute_inline_hud_layout(
            OverlayPosition::TopLeft,
            540,
            4,
            12,
            5,
            48,
            base_metrics,
        );
        assert_eq!(left_a.status_x, 4);
        assert!(left_a.cpu_spark_x > left_a.cpu_val_x);
        assert!(left_a.mem_label_x > left_a.cpu_spark_x + 48);
        assert!(left_a.io_spark_x + 48 <= 540 - 4);

        // 右上角模式：最右侧 IO 折线的右边缘必须紧贴 (canvas_w - pad)
        let right_a = compute_inline_hud_layout(
            OverlayPosition::TopRight,
            540,
            4,
            12,
            5,
            48,
            base_metrics,
        );
        assert_eq!(right_a.io_spark_x + 48, 540 - 4);
        assert!(right_a.status_x >= 4);
    }

    #[test]
    fn classify_ace_process_slot_matches_case_variants_and_32bit_without_false_positives() {
        for sguard in [
            "SGuard64.exe",
            "sguard64.exe",
            "SGuard32.exe",
            "sguard.exe",
            "SGuard64",
            r"C:\Program Files\AntiCheatExpert\SGuard\x86\SGuard32.exe",
        ] {
            assert_eq!(classify_ace_process_slot(sguard), Some(0), "failed on {sguard}");
        }

        for svc in [
            "SGuardSvc64.exe",
            "sguardsvc64.exe",
            "SGuardSvc32.exe",
            "sguardsvc.exe",
            "SGuardSvc64",
        ] {
            assert_eq!(classify_ace_process_slot(svc), Some(1), "failed on {svc}");
        }

        for tray in ["ACE-Tray.exe", "Ace-Tray.exe", "ace-tray.exe", "ace-tray"] {
            assert_eq!(classify_ace_process_slot(tray), Some(2), "failed on {tray}");
        }

        for service in [
            "ACE-Service64.exe",
            "ace-service64.exe",
            "ACE-Service32.exe",
            "ace-service.exe",
            "ACEService.exe",
        ] {
            assert_eq!(classify_ace_process_slot(service), Some(3), "failed on {service}");
        }

        for non_target in [
            "SGuardUpdate64.exe",
            "SGuardUpdate32.exe",
            "CFHD.exe",
            "FuckACE.exe",
            "",
        ] {
            assert_eq!(classify_ace_process_slot(non_target), None, "false positive on {non_target}");
        }
    }
}
