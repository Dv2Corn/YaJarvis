//! Управление автономным аудиодемоном `jarvis-vqe` по Unix DGRAM сокету `/tmp/jarvisd/vqe.ctl`.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[cfg(unix)]
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

pub const DEFAULT_CTL_SOCKET: &str = "/tmp/jarvisd/vqe.ctl";

static DESIRED_MUTE: AtomicBool = AtomicBool::new(false);
static MUTE_PENDING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct VqeStatus {
    pub available: bool,
    pub preset: String,
    pub doa_deg: Option<f64>,
    pub active_zone: Option<i64>,
    pub omni_mic: Option<i64>,
    pub degraded: bool,
    pub mic_health: Vec<f64>,
    pub speak_shift_ms: Option<f64>,
    pub frames: u64,
    pub xruns: u64,
    pub muted: bool,
    pub fallback_raw: bool,
    pub direct_wake: bool,
    pub ref_active: bool,
    pub ref_packets: u64,
    pub device: String,
    pub channels: u32,
    pub mic_channels: u32,
    pub speaker_channels: u32,
    pub rate: u32,
    pub pick: u32,
    pub silent_ms: u64,
    pub reopens: u64,
    pub reason: String,
}

#[cfg(any(target_os = "linux", test))]
const BUNDLED_JARVISD_SH: &str = include_str!("../../../station/jarvisd.sh");

pub(crate) fn elf_userland(path: &std::path::Path) -> Option<&'static str> {
    use std::io::Read;
    let mut header = [0u8; 20];
    std::fs::File::open(path).ok()?.read_exact(&mut header).ok()?;
    if !header.starts_with(b"\x7fELF") || header[5] != 1 {
        return None;
    }
    match (header[4], u16::from_le_bytes([header[18], header[19]])) {
        (1, 40) => Some("armhf"),
        (2, 183) => Some("arm64"),
        _ => None,
    }
}

pub(crate) fn detect_userland_in(paths: &[&std::path::Path]) -> Option<&'static str> {
    paths.iter().find_map(|p| elf_userland(p))
}

#[cfg(target_os = "linux")]
pub(crate) fn detect_station_userland(data_dir: &std::path::Path) -> Option<&'static str> {
    // The executable loading the libraries is authoritative, even on a 64-bit kernel.
    // An outdated tap can be the wrong ABI after a firmware or manual update.
    if let Some(ul) = detect_userland_in(&[
        std::path::Path::new("/system/vendor/quasar/maind"),
        std::path::Path::new("/system/vendor/quasar/libs/libyandex_evil.so"),
        std::path::Path::new("/system/vendor/quasar/libs/libyandex_vqe.so"),
        std::path::Path::new("/system/vendor/quasar/lib/libyandex_evil.so"),
        std::path::Path::new("/system/vendor/quasar/lib/libyandex_vqe.so"),
        std::path::Path::new("/system/vendor/quasar/libs/libasound.so.2"),
        std::path::Path::new("/system/vendor/quasar/lib/libasound.so.2"),
    ]) {
        return Some(ul);
    }
    let has_a64 = std::path::Path::new("/lib/ld-linux-aarch64.so.1").is_file();
    let has_a32 = std::path::Path::new("/lib/ld-linux-armhf.so.3").is_file();
    match (has_a64, has_a32) {
        (true, false) => Some("arm64"),
        (false, true) => Some("armhf"),
        _ => elf_userland(&data_dir.join("vqe_tap.so")),
    }
}

#[cfg(any(target_os = "linux", test))]
#[allow(dead_code)]
fn write_executable_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("bin");
    let tmp = path.with_file_name(format!(".{fname}.tmp"));
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(std::fs::Permissions::from_mode(0o755))?;
        }
        f.sync_all()?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&tmp, path)?;
    if let Some(parent) = path.parent() {
        let _ = jarvis_station::sync_dir(parent);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn bundled_vqe(userland: &str) -> Option<&'static [u8]> {
    match userland {
        #[cfg(bundled_vqe_armhf)]
        "armhf" => Some(include_bytes!(env!("JARVIS_VQE_ARMHF_PATH"))),
        #[cfg(bundled_vqe_arm64)]
        "arm64" => Some(include_bytes!(env!("JARVIS_VQE_ARM64_PATH"))),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn bundled_tap(userland: &str) -> Option<&'static [u8]> {
    match userland {
        #[cfg(bundled_tap_armhf)]
        "armhf" => Some(include_bytes!(env!("JARVIS_TAP_ARMHF_PATH"))),
        #[cfg(bundled_tap_arm64)]
        "arm64" => Some(include_bytes!(env!("JARVIS_TAP_ARM64_PATH"))),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn bundled_bio(userland: &str) -> Option<&'static [u8]> {
    match userland {
        #[cfg(bundled_bio_armhf)]
        "armhf" => Some(include_bytes!(env!("JARVIS_BIO_ARMHF_PATH"))),
        #[cfg(bundled_bio_arm64)]
        "arm64" => Some(include_bytes!(env!("JARVIS_BIO_ARM64_PATH"))),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn ensure_helper(data_dir: &std::path::Path, name: &str, userland: &str, bytes: &[u8]) {
    let target = data_dir.join(name);
    let existed = target.is_file();
    if existed && std::fs::read(&target).as_deref().is_ok_and(|cur| cur == bytes) {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(&target)
            && (meta.permissions().mode() & 0o111) == 0
        {
            let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755));
        }
        return;
    }
    match write_executable_atomic(&target, bytes) {
        Ok(()) => log::info!(
            "автономный режим: {} {name} ({userland})",
            if existed { "обновлён" } else { "установлен" }
        ),
        Err(e) => log::warn!("автономный режим: не удалось записать {name}: {e}"),
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn ensure_jarvisd_sh(data_dir: &std::path::Path) {
    let target = data_dir.join("jarvisd.sh");
    if !target.is_file() {
        return;
    }
    let normalized = BUNDLED_JARVISD_SH.replace('\r', "");
    let bytes = normalized.as_bytes();
    if std::fs::read(&target).as_deref().is_ok_and(|cur| cur == bytes) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = std::fs::metadata(&target)
                && (meta.permissions().mode() & 0o111) == 0
            {
                let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755));
            }
        }
        return;
    }
    match write_executable_atomic(&target, bytes) {
        Ok(()) => log::info!("автономный режим: обновлён jarvisd.sh"),
        Err(e) => log::warn!("автономный режим: не удалось обновить jarvisd.sh: {e}"),
    }
}

/// Обновляет оба пути захвата микрофона, биометрию и скрипт запуска при замене ядра.
pub fn ensure_station_helpers(data_dir: &std::path::Path) {
    #[cfg(target_os = "linux")]
    {
        if !data_dir.join("jarvisd.sh").is_file() {
            return;
        }
        ensure_jarvisd_sh(data_dir);
        let Some(ul) = detect_station_userland(data_dir) else {
            return;
        };
        if let Some(bytes) = bundled_vqe(ul) {
            ensure_helper(data_dir, "jarvis-vqe", ul, bytes);
        }
        if let Some(bytes) = bundled_tap(ul) {
            // Atomic rename leaves the running voice daemon intact until its next start.
            ensure_helper(data_dir, "vqe_tap.so", ul, bytes);
        }
        if let Some(bytes) = bundled_bio(ul) {
            ensure_helper(data_dir, "jarvis-bio", ul, bytes);
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = data_dir;
}

#[cfg(any(unix, test))]
pub(crate) fn script_supports(data_dir: &std::path::Path, token: &str) -> bool {
    std::fs::read_to_string(data_dir.join("jarvisd.sh"))
        .is_ok_and(|script| script.contains(token))
}

#[cfg(any(unix, test))]
fn verify_no_alice_ready_at(
    data_dir: &std::path::Path,
    expected_userland: Option<&str>,
) -> Result<(), String> {
    let script_path = data_dir.join("jarvisd.sh");
    if !script_path.is_file() {
        return Ok(());
    }
    let vqe_path = data_dir.join("jarvis-vqe");
    if !vqe_path.is_file() {
        return Err(
            "Режим без Алисы пока недоступен на этой колонке: нет модуля микрофона jarvis-vqe. Обновите Джарвиса через панель или установщик."
                .into(),
        );
    }
    if let (Some(expected), Some(actual)) = (expected_userland, elf_userland(&vqe_path))
        && expected != actual
    {
        return Err(
            "Модуль микрофона jarvis-vqe собран под другую архитектуру — обновите Джарвиса через панель или установщик."
                .into(),
        );
    }
    let script = std::fs::read_to_string(&script_path).unwrap_or_default();
    if !script.contains("no_alice_on")
        || !script.contains("jarvis-vqe")
        || !script.contains("apply_mode")
    {
        return Err(
            "Служба запуска jarvisd.sh устарела и не поддерживает режим без Алисы — обновите Джарвиса через панель или установщик."
                .into(),
        );
    }
    Ok(())
}

/// Проверяет готовность колонки к безопасному включению режима «Без Алисы».
pub fn verify_no_alice_ready(data_dir: &std::path::Path) -> Result<(), String> {
    ensure_station_helpers(data_dir);
    #[cfg(unix)]
    {
        #[cfg(target_os = "linux")]
        let expected = detect_station_userland(data_dir);
        #[cfg(not(target_os = "linux"))]
        let expected = {
            let tap = data_dir.join("vqe_tap.so");
            detect_userland_in(&[tap.as_path()])
        };
        verify_no_alice_ready_at(data_dir, expected)
    }
    #[cfg(not(unix))]
    {
        let _ = data_dir;
        Ok(())
    }
}

pub fn ctl_path() -> std::path::PathBuf {
    std::env::var_os("JARVIS_VQE_CTL")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(DEFAULT_CTL_SOCKET))
}

pub fn is_standalone_vqe() -> bool {
    cfg!(unix) && ctl_path().exists()
}

pub fn parse_status(raw: &str) -> Option<VqeStatus> {
    let mut s: VqeStatus = serde_json::from_str(raw).ok()?;
    s.available = true;
    Some(s)
}

#[cfg(unix)]
fn send_only(payload: &Value) -> bool {
    use std::os::unix::net::UnixDatagram;
    let p = ctl_path();
    if !p.exists() {
        return false;
    }
    let Ok(sock) = UnixDatagram::unbound() else {
        return false;
    };
    let _ = sock.set_nonblocking(true);
    sock.send_to(payload.to_string().as_bytes(), &p).is_ok()
}

#[cfg(not(unix))]
fn send_only(_payload: &Value) -> bool {
    false
}

#[cfg(unix)]
fn request(payload: &Value, timeout_ms: u64) -> Result<String, String> {
    use std::os::unix::net::UnixDatagram;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    let dst = ctl_path();
    if !Path::new(&dst).exists() {
        return Err("автономный VQE не запущен".into());
    }
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let reply_path = format!("/tmp/jarvisd/.ctl-reply-{}-{ns}.sock", std::process::id());
    struct Guard(String);
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _guard = Guard(reply_path.clone());
    let sock = UnixDatagram::bind(&reply_path).map_err(|e| format!("vqe ctl bind: {e}"))?;
    let timeout = Some(Duration::from_millis(timeout_ms));
    sock.set_read_timeout(timeout).map_err(|e| format!("vqe ctl timeout: {e}"))?;
    sock.set_write_timeout(timeout).map_err(|e| format!("vqe ctl timeout: {e}"))?;
    sock.send_to(payload.to_string().as_bytes(), &dst)
        .map_err(|e| format!("vqe ctl send: {e}"))?;
    let mut buf = [0u8; 4096];
    let n = sock.recv(&mut buf).map_err(|e| format!("vqe ctl recv: {e}"))?;
    Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
}

#[cfg(not(unix))]
fn request(_payload: &Value, _timeout_ms: u64) -> Result<String, String> {
    Err("vqe.ctl доступен только на колонке".into())
}

pub fn set_volume(level_0_10: i64) -> bool {
    send_only(&json!({"op": "volume", "level": level_0_10.clamp(0, 10)}))
}

pub fn set_asr_mode(active: bool) -> bool {
    send_only(&json!({"op": "asr", "active": active}))
}

pub fn set_mute(muted: bool) -> bool {
    DESIRED_MUTE.store(muted, Ordering::Release);
    let sent = send_only(&json!({"op": "mute", "muted": muted}));
    MUTE_PENDING.store(!sent, Ordering::Release);
    sent
}

#[cfg(target_os = "linux")]
fn ctl_socket_stamp() -> Option<(u64, u64, i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(ctl_path()).ok()?;
    Some((m.dev(), m.ino(), m.mtime(), m.mtime_nsec()))
}

#[cfg(target_os = "linux")]
fn sync_mute_if_needed(last_stamp: &mut Option<(u64, u64, i64, i64)>) {
    let Some(cur) = ctl_socket_stamp() else {
        *last_stamp = None;
        return;
    };
    let pending = MUTE_PENDING.load(Ordering::Acquire);
    if !pending && *last_stamp == Some(cur) {
        return;
    }
    let desired = DESIRED_MUTE.load(Ordering::Acquire);
    if send_only(&json!({"op": "mute", "muted": desired})) {
        MUTE_PENDING.store(false, Ordering::Release);
        *last_stamp = Some(cur);
    } else {
        MUTE_PENDING.store(true, Ordering::Release);
    }
}

#[cfg(target_os = "linux")]
fn wait_and_sync_mute(last_stamp: &mut Option<(u64, u64, i64, i64)>) {
    *last_stamp = None;
    for _ in 0..20 {
        sync_mute_if_needed(last_stamp);
        if last_stamp.is_some() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
}

pub fn status() -> Option<VqeStatus> {
    if let Ok(raw) = request(&json!({"op": "status"}), 400)
        && let Some(st) = parse_status(&raw)
    {
        return Some(st);
    }
    #[cfg(target_os = "android")]
    {
        return cached_android_status();
    }
    #[cfg(not(target_os = "android"))]
    None
}

/// Свежий статус для ручной проверки в веб-панели (`GET /api/hw/vqe`):
/// на Android снимает актуальный замер всех капсул с `yio_audio:9850`.
pub fn status_fresh() -> Option<VqeStatus> {
    if let Ok(raw) = request(&json!({"op": "status"}), 400)
        && let Some(st) = parse_status(&raw)
    {
        return Some(st);
    }
    #[cfg(target_os = "android")]
    {
        return refresh_android_mics();
    }
    #[cfg(not(target_os = "android"))]
    None
}

#[cfg(any(target_os = "android", test))]
mod yio_mics {
    use super::VqeStatus;
    use crate::mic_stats::Block;

    fn read_varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
        let mut val = 0u64;
        let mut shift = 0u32;
        while *pos < buf.len() && shift <= 63 {
            let b = buf[*pos];
            *pos += 1;
            val |= u64::from(b & 0x7f) << shift;
            if (b & 0x80) == 0 {
                return Some(val);
            }
            shift += 7;
        }
        None
    }

    fn skip_field(buf: &[u8], pos: &mut usize, wt: u8) -> Option<()> {
        match wt {
            0 => {
                read_varint(buf, pos)?;
                Some(())
            }
            1 => {
                *pos = pos.checked_add(8)?;
                (*pos <= buf.len()).then_some(())
            }
            2 => {
                let len = usize::try_from(read_varint(buf, pos)?).ok()?;
                *pos = pos.checked_add(len)?;
                (*pos <= buf.len()).then_some(())
            }
            5 => {
                *pos = pos.checked_add(4)?;
                (*pos <= buf.len()).then_some(())
            }
            _ => None,
        }
    }

    pub(super) fn pcm_dbfs(pcm: &[u8]) -> f32 {
        let samples = pcm.len() / 2;
        if samples == 0 {
            return -140.0;
        }
        let mut sum_sq = 0.0f64;
        for chunk in pcm.chunks_exact(2) {
            let s = f64::from(i16::from_le_bytes([chunk[0], chunk[1]]));
            sum_sq += s * s;
        }
        let rms = (sum_sq / samples as f64).sqrt();
        if rms <= 0.0 {
            -140.0
        } else {
            (20.0 * (rms / 32768.0).log10()).clamp(-140.0, 0.0) as f32
        }
    }

    /// Извлекает уровни `raw_mic_0..N` и активного референса (`lb_0`/`lb_1`/`raw_spk_0`/`raw_spk_1`)
    /// из одного пакета `QuasarMessage` (`field 158: IOAudioChannels`).
    pub(super) fn parse_packet_block(pkt: &[u8]) -> Option<Block> {
        let mut mics: [Option<f32>; 16] = [None; 16];
        let mut max_idx: Option<usize> = None;
        let mut spk_max: Option<f32> = None;
        let mut pos = 0usize;

        while pos < pkt.len() {
            let tag = read_varint(pkt, &mut pos)?;
            let fn_num = tag >> 3;
            let wt = (tag & 7) as u8;
            if fn_num == 158 && wt == 2 {
                let slen = usize::try_from(read_varint(pkt, &mut pos)?).ok()?;
                let end = pos.checked_add(slen)?;
                if end > pkt.len() {
                    return None;
                }
                let sub = &pkt[pos..end];
                pos = end;

                let mut sp = 0usize;
                while sp < sub.len() {
                    let ctag = read_varint(sub, &mut sp)?;
                    let cfn = ctag >> 3;
                    let cwt = (ctag & 7) as u8;
                    if cfn == 1 && cwt == 2 {
                        let clen = usize::try_from(read_varint(sub, &mut sp)?).ok()?;
                        let cend = sp.checked_add(clen)?;
                        if cend > sub.len() {
                            return None;
                        }
                        let ch = &sub[sp..cend];
                        sp = cend;

                        let mut cp = 0usize;
                        let mut name: Option<&str> = None;
                        let mut pcm: Option<&[u8]> = None;
                        while cp < ch.len() {
                            let ftag = read_varint(ch, &mut cp)?;
                            let ffn = ftag >> 3;
                            let fwt = (ftag & 7) as u8;
                            if ffn == 2 && fwt == 2 {
                                let l = usize::try_from(read_varint(ch, &mut cp)?).ok()?;
                                let e = cp.checked_add(l)?;
                                if e > ch.len() {
                                    return None;
                                }
                                name = std::str::from_utf8(&ch[cp..e]).ok();
                                cp = e;
                            } else if ffn == 3 && fwt == 2 {
                                let l = usize::try_from(read_varint(ch, &mut cp)?).ok()?;
                                let e = cp.checked_add(l)?;
                                if e > ch.len() {
                                    return None;
                                }
                                pcm = Some(&ch[cp..e]);
                                cp = e;
                            } else {
                                skip_field(ch, &mut cp, fwt)?;
                            }
                        }

                        if let (Some(nm), Some(data)) = (name, pcm)
                            && data.len() >= 2
                        {
                            if let Some(idx_str) = nm.strip_prefix("raw_mic_")
                                && let Ok(idx) = idx_str.parse::<usize>()
                                && idx < mics.len()
                            {
                                mics[idx] = Some(pcm_dbfs(data));
                                max_idx = Some(max_idx.map_or(idx, |m| m.max(idx)));
                            } else if matches!(nm, "lb_0" | "lb_1" | "raw_spk_0" | "raw_spk_1") {
                                let db = pcm_dbfs(data);
                                spk_max = Some(spk_max.map_or(db, |cur| cur.max(db)));
                            }
                        }
                    } else {
                        skip_field(sub, &mut sp, cwt)?;
                    }
                }
            } else {
                skip_field(pkt, &mut pos, wt)?;
            }
        }

        let count = max_idx? + 1;
        let mut out_mics = Vec::with_capacity(count);
        for slot in mics.iter().take(count) {
            out_mics.push((*slot)?);
        }
        Some(Block {
            mics: out_mics,
            spk: spk_max.unwrap_or(-120.0),
        })
    }

    pub(super) fn status_from_blocks(blocks: &[Block], total_frames: u64) -> Option<VqeStatus> {
        let first = blocks.first()?;
        let n = first.mics.len();
        if n == 0 {
            return None;
        }
        let mut levels = Vec::with_capacity(n);
        for c in 0..n {
            let mut sum_p = 0.0f64;
            let mut cnt = 0usize;
            for b in blocks {
                if let Some(&db) = b.mics.get(c)
                    && db.is_finite()
                {
                    sum_p += 10f64.powf(f64::from(db) / 10.0);
                    cnt += 1;
                }
            }
            if cnt == 0 {
                return None;
            }
            levels.push(10.0 * (sum_p / cnt as f64).max(1e-14).log10());
        }

        let all_silent = levels.iter().all(|&l| l <= -110.0);
        let mut sorted = levels.clone();
        sorted.sort_by(f64::total_cmp);
        let med = sorted[sorted.len() / 2];

        let mic_health: Vec<f64> = if all_silent {
            vec![0.0; n]
        } else {
            levels
                .iter()
                .map(|&lvl| {
                    if lvl <= -110.0 {
                        0.0
                    } else if lvl >= med {
                        (1.0 - (lvl - med) * 0.005).clamp(0.96, 1.0)
                    } else {
                        (1.0 - (med - lvl) / 25.0).clamp(0.0, 1.0)
                    }
                })
                .collect()
        };
        let degraded = !all_silent && mic_health.iter().any(|&h| h < 0.5);

        Some(VqeStatus {
            available: true,
            preset: "yio_audio".into(),
            degraded,
            mic_health,
            frames: total_frames,
            muted: all_silent,
            device: "127.0.0.1:9850".into(),
            channels: n as u32,
            mic_channels: n as u32,
            speaker_channels: 2,
            rate: 16000,
            ..VqeStatus::default()
        })
    }
}

#[cfg(target_os = "android")]
static ANDROID_VQE_STATE: std::sync::OnceLock<
    std::sync::Mutex<(Option<(std::time::Instant, VqeStatus)>, u64)>,
> = std::sync::OnceLock::new();

#[cfg(target_os = "android")]
fn cached_android_status() -> Option<VqeStatus> {
    let lock = ANDROID_VQE_STATE.get_or_init(|| std::sync::Mutex::new((None, 0)));
    let guard = lock.lock().ok()?;
    guard
        .0
        .as_ref()
        .filter(|(at, _)| at.elapsed() < std::time::Duration::from_secs(90))
        .map(|(_, st)| st.clone())
}

#[cfg(target_os = "android")]
pub fn refresh_android_mics() -> Option<VqeStatus> {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
    use std::time::{Duration, Instant};

    let lock = ANDROID_VQE_STATE.get_or_init(|| std::sync::Mutex::new((None, 0)));
    let mut guard = lock.lock().ok()?;
    if let Some((at, ref st)) = guard.0
        && at.elapsed() < Duration::from_millis(900)
    {
        return Some(st.clone());
    }

    let port: u16 = std::env::var("JARVIS_YIO_AUDIO_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(9850);
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(250)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));

    // QuasarMessage { 159: IOChannelRequest { 2: EmptyMessage (raw mics + loopback) } }
    const SUB_ALL: [u8; 9] = [0x05, 0x00, 0x00, 0x00, 0xfa, 0x09, 0x02, 0x12, 0x00];
    stream.write_all(&SUB_ALL).ok()?;

    let deadline = Instant::now() + Duration::from_millis(560);
    let mut blocks = Vec::with_capacity(9);
    let mut pkt = Vec::new();
    while blocks.len() < 8 && Instant::now() < deadline {
        let mut hdr = [0u8; 4];
        if stream.read_exact(&mut hdr).is_err() {
            break;
        }
        let plen = u32::from_le_bytes(hdr) as usize;
        if plen == 0 || plen > 262_144 {
            break;
        }
        pkt.resize(plen, 0);
        if stream.read_exact(&mut pkt).is_err() {
            break;
        }
        if let Some(b) = yio_mics::parse_packet_block(&pkt) {
            blocks.push(b);
        }
    }
    drop(stream);

    if blocks.is_empty() {
        return guard.0.as_ref().map(|(_, st)| st.clone());
    }
    guard.1 = guard.1.saturating_add(blocks.len() as u64);
    let st = yio_mics::status_from_blocks(&blocks, guard.1)?;
    guard.0 = Some((Instant::now(), st.clone()));
    drop(guard);

    crate::mic_stats::record_probed_blocks(&blocks);
    Some(st)
}

pub fn loopback_test() -> Result<Value, String> {
    let raw = request(&json!({"op": "loopback_test"}), 6000)?;
    serde_json::from_str(&raw).map_err(|_| "неверный ответ loopback_test".into())
}

#[cfg(any(target_os = "linux", test))]
#[derive(Default)]
struct CaptureWatch {
    checked: bool,
    down_since: Option<u64>,
    last_attempt: Option<u64>,
    down_retries: u8,
    saw_signal: bool,
    flat_since: Option<u64>,
    flat_retries: u8,
}

#[cfg(any(target_os = "linux", test))]
impl CaptureWatch {
    // A live socket can carry only zeros, including from the very first packet.
    // One restart per outage. Only bypass VQE if the hardware also confirms
    // a stuck input or there is sound on the mics that never reaches KWS.
    fn check_signal(&mut self, now: u64, signal: bool, after_bt: bool,
                    confirmed: impl FnOnce() -> bool) -> Option<&'static str> {
        if signal {
            self.saw_signal = true;
            self.flat_since = None;
            self.flat_retries = 0;
            return None;
        }
        let flat_for = now.saturating_sub(*self.flat_since.get_or_insert(now));
        if (!after_bt && flat_for < 12) || self.flat_retries >= 2
            || self.last_attempt.is_some_and(|at| now.saturating_sub(at) < 30) {
            return None;
        }
        if (self.flat_retries > 0 || (self.saw_signal && !after_bt)) && !confirmed() {
            return None;
        }
        self.last_attempt = Some(now);
        self.down_since = None;
        self.flat_retries += 1;
        Some(if self.flat_retries == 1 { "restart" } else { "raw" })
    }

    fn action(&mut self, now: u64, enabled: bool, online: bool) -> Option<&'static str> {
        if !enabled {
            *self = Self::default();
            return None;
        }
        if online {
            self.down_since = None;
            self.down_retries = 0;
        } else {
            self.down_since.get_or_insert(now);
        }
        // The supervisor replaces jarvisd without stopping the previous capture binary.
        if !self.checked {
            self.checked = true;
            return Some("refresh");
        }
        // Allow time for the isolated probe, ALSA negotiation, and in-process reopen.
        // Back off and cap consecutive restarts so a dead ALSA driver is not hammered every 30 s.
        let since_attempt = self.last_attempt.map_or(u64::MAX, |t| now.saturating_sub(t));
        if now.saturating_sub(self.down_since?) < 18 {
            return None;
        }
        let (min_wait, cmd) = match self.down_retries {
            // A single burst before a crash must not switch raw back to restart within 60 s.
            0 => (30, if since_attempt < 60 { "raw" } else { "restart" }),
            1 => (30, "raw"),
            2 => (120, "restart"),
            3 => (300, "raw"),
            _ => return None,
        };
        if since_attempt < min_wait {
            return None;
        }
        self.last_attempt = Some(now);
        self.down_retries = self.down_retries.saturating_add(1);
        Some(cmd)
    }
}

#[cfg(any(target_os = "linux", test))]
fn input_confirms_failure(vqe: &VqeStatus, blocks: &[crate::mic_stats::Block]) -> bool {
    if vqe.muted || vqe.fallback_raw {
        return false;
    }
    // A silent room or the echo canceller suppressing the speaker is normal.
    vqe.silent_ms >= 3000 || blocks.iter().rev().take(6)
        .any(|b| b.spk < -70.0 && b.mics.iter().any(|&db| db > -65.0))
}

#[cfg(target_os = "linux")]
pub fn spawn_watchdog(
    store: crate::settings::Store,
    data_dir: std::path::PathBuf,
    mic: std::sync::Arc<crate::audio::Mic>,
) {
    std::thread::Builder::new()
        .name("vqe-watchdog".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            let mut watch = CaptureWatch::default();
            let start = std::time::Instant::now();
            let script = data_dir.join("jarvisd.sh");
            let mut last_ctl_stamp = None;
            sync_mute_if_needed(&mut last_ctl_stamp);
            loop {
                std::thread::sleep(std::time::Duration::from_secs(3));
                sync_mute_if_needed(&mut last_ctl_stamp);
                let enabled = store.with(|s| s.standalone_no_alice)
                    && !mic.is_muted()
                    && !mic.is_external_override()
                    && script.is_file()
                    && data_dir.join("jarvis-vqe").is_file()
                    && data_dir.join("no-alice").is_file()
                    && !data_dir.join("no-mic").exists()
                    && !crate::alice::voice_daemon_running();
                let now = start.elapsed().as_secs();
                let online = mic.online();
                let after_bt = enabled && mic.bluetooth_capture_stalled();
                let Some(action) = watch.action(now, enabled, online).or_else(|| {
                    if !enabled || (!online && !after_bt) { return None; }
                    watch.check_signal(now, mic.signal_recent(), after_bt, || {
                        status().is_some_and(|vqe| input_confirms_failure(&vqe, &crate::mic_stats::read_blocks()))
                    })
                }) else {
                    continue;
                };
                if action != "refresh" {
                    if mic.is_muted() || mic.is_external_override() { continue; }
                    let reason = if online { "постоянный уровень PCM" } else { "нет кадров" };
                    let context = if after_bt { " после смены Bluetooth" } else { "" };
                    log::warn!("микрофон{context}: {reason}, jarvisd.sh ensure-vqe {action}");
                }
                match std::process::Command::new("sh").arg(&script).args(["ensure-vqe", action]).status() {
                    Ok(s) if s.success() => {
                        if action != "refresh" || MUTE_PENDING.load(Ordering::Acquire) {
                            wait_and_sync_mute(&mut last_ctl_stamp);
                        } else {
                            sync_mute_if_needed(&mut last_ctl_stamp);
                        }
                    }
                    Ok(s) => log::warn!("автономный режим: ensure-vqe {action}: {s}"),
                    Err(e) => log::warn!("автономный режим: ensure-vqe {action}: {e}"),
                }
            }
        })
        .ok();
}

#[cfg(not(target_os = "linux"))]
pub fn spawn_watchdog(
    _store: crate::settings::Store,
    _data_dir: std::path::PathBuf,
    _mic: std::sync::Arc<crate::audio::Mic>,
) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_pcm_at_boot_retries_once_then_requires_evidence_to_bypass_vqe() {
        let mut w = CaptureWatch::default();
        assert_eq!(w.action(3, true, true), Some("refresh"));
        assert_eq!(w.check_signal(6, false, false, || false), None);
        assert_eq!(w.check_signal(15, false, false, || false), None);
        assert_eq!(w.check_signal(18, false, false, || false), Some("restart"));
        assert_eq!(w.check_signal(24, false, true, || true), None);
        assert_eq!(w.check_signal(48, false, false, || false), None);
        assert_eq!(w.check_signal(51, false, false, || true), Some("raw"));
        assert_eq!(w.check_signal(100, false, false, || true), None);
        assert_eq!(w.check_signal(103, true, false, || true), None);
        assert_eq!(w.check_signal(109, false, true, || false), Some("restart"));
        assert_eq!(w.action(112, false, true), None);
        assert_eq!(w.flat_retries, 0);
    }

    #[test]
    fn silence_echo_and_mute_do_not_confirm_a_stuck_filter() {
        let mut vqe = VqeStatus::default();
        let mic = crate::mic_stats::parse("-53 -60 -96");
        assert!(input_confirms_failure(&vqe, &mic));
        assert!(!input_confirms_failure(&vqe, &crate::mic_stats::parse("-87 -83 -99\n-40 -39 -37")));
        vqe.silent_ms = 4000;
        assert!(input_confirms_failure(&vqe, &[]));
        vqe.muted = true;
        assert!(!input_confirms_failure(&vqe, &mic));
        vqe.muted = false;
        vqe.fallback_raw = true;
        assert!(!input_confirms_failure(&vqe, &mic));
    }

    #[test]
    fn capture_watch_retries_stalled_audio_then_bypasses_vqe() {
        let mut w = CaptureWatch::default();
        assert_eq!(w.action(3, true, false), Some("refresh"));
        assert_eq!(w.action(18, true, false), None);
        assert_eq!(w.action(21, true, false), Some("restart"));
        assert_eq!(w.action(48, true, false), None);
        assert_eq!(w.action(51, true, false), Some("raw"));
        assert_eq!(w.action(168, true, false), None);
        assert_eq!(w.action(171, true, false), Some("restart"));
        assert_eq!(w.action(468, true, false), None);
        assert_eq!(w.action(471, true, false), Some("raw"));
        assert_eq!(w.action(900, true, false), None);
        assert_eq!(w.action(1200, true, false), None);
        // Recovery resets retry count.
        assert_eq!(w.action(1203, true, true), None);
        assert_eq!(w.down_retries, 0);
        assert_eq!(w.action(1206, true, false), None);
        assert_eq!(w.action(1224, true, false), Some("restart"));
        // A single burst right after restart still falls back to raw within 60 s.
        assert_eq!(w.action(1227, true, true), None);
        assert_eq!(w.action(1230, true, false), None);
        assert_eq!(w.action(1251, true, false), None);
        assert_eq!(w.action(1254, true, false), Some("raw"));
    }

    #[test]
    fn capture_watch_leaves_healthy_and_disabled_capture_alone() {
        let mut w = CaptureWatch::default();
        assert_eq!(w.action(3, true, true), Some("refresh"));
        assert_eq!(w.action(33, true, true), None);
        assert_eq!(w.action(36, true, false), None);
        assert_eq!(w.action(39, true, true), None);
        assert_eq!(w.action(60, true, false), None);
        assert_eq!(w.action(90, false, false), None);
        assert_eq!(w.action(180, false, false), None);
        assert_eq!(w.action(183, true, true), Some("refresh"));
    }

    #[test]
    fn parses_vqe_status_json() {
        let raw = r#"{"preset":"yandexmicro","doa_deg":127.5,"active_zone":2,"omni_mic":0,"degraded":false,"mic_health":[0.98,0.97,0.96,0.99],"speak_shift_ms":14.2,"frames":4200,"xruns":0,"muted":false,"fallback_raw":true}"#;
        let st = parse_status(raw).unwrap();
        assert!(st.available);
        assert_eq!(st.preset, "yandexmicro");
        assert_eq!(st.doa_deg, Some(127.5));
        assert_eq!(st.active_zone, Some(2));
        assert_eq!(st.mic_health.len(), 4);
        assert!(!st.degraded);
        assert!(st.fallback_raw);

        let without_fallback = r#"{"preset":"cucumber","frames":10}"#;
        assert!(!parse_status(without_fallback).unwrap().fallback_raw);
    }

    #[test]
    fn ensure_jarvisd_sh_updates_only_when_present_with_lf() {
        let dir = std::env::temp_dir().join(format!("jarvis-sh-test-{}", crate::settings::rand_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();

        // Skips when jarvisd.sh does not exist (non-station / desktop)
        ensure_jarvisd_sh(&dir);
        assert!(!dir.join("jarvisd.sh").exists());

        // Updates stale script to bundled LF script
        let target = dir.join("jarvisd.sh");
        std::fs::write(&target, "#!/bin/sh\r\necho old\r\n").unwrap();
        ensure_jarvisd_sh(&dir);
        let first = std::fs::read(&target).unwrap();
        assert!(!first.contains(&b'\r'));
        assert!(script_supports(&dir, "apply_mode"));
        assert!(script_supports(&dir, "reboot)"));

        // Idempotent on second call
        ensure_jarvisd_sh(&dir);
        assert_eq!(std::fs::read(&target).unwrap(), first);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_elf_userland_and_verifies_no_alice_readiness() {
        let dir = std::env::temp_dir().join(format!("jarvis-vqe-test-{}", crate::settings::rand_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();

        let make_elf = |class: u8, machine: u16| -> Vec<u8> {
            let mut h = vec![0u8; 20];
            h[..6].copy_from_slice(b"\x7fELF\x00\x01");
            h[4] = class;
            h[18..20].copy_from_slice(&machine.to_le_bytes());
            h
        };

        let p_hf = dir.join("bin-hf");
        let p_64 = dir.join("bin-64");
        let p_bad = dir.join("not-elf");
        std::fs::write(&p_hf, make_elf(1, 40)).unwrap();
        std::fs::write(&p_64, make_elf(2, 183)).unwrap();
        std::fs::write(&p_bad, b"#!/bin/sh\n").unwrap();
        assert_eq!(elf_userland(&p_hf), Some("armhf"));
        assert_eq!(elf_userland(&p_64), Some("arm64"));
        assert_eq!(elf_userland(&p_bad), None);
        assert_eq!(detect_userland_in(&[p_bad.as_path(), p_64.as_path()]), Some("arm64"));

        // Without jarvisd.sh it is considered non-station / ready
        assert!(verify_no_alice_ready_at(&dir, Some("arm64")).is_ok());

        // Outdated jarvisd.sh + missing jarvis-vqe
        std::fs::write(dir.join("jarvisd.sh"), "#!/bin/sh\necho legacy\n").unwrap();
        let err_missing = verify_no_alice_ready_at(&dir, Some("arm64")).unwrap_err();
        assert!(err_missing.contains("jarvis-vqe"));

        // Mismatched userland
        write_executable_atomic(&dir.join("jarvis-vqe"), &make_elf(1, 40)).unwrap();
        let err_arch = verify_no_alice_ready_at(&dir, Some("arm64")).unwrap_err();
        assert!(err_arch.contains("архитектуру"));

        // Matching arch, but outdated jarvisd.sh
        write_executable_atomic(&dir.join("jarvis-vqe"), &make_elf(2, 183)).unwrap();
        let err_sh = verify_no_alice_ready_at(&dir, Some("arm64")).unwrap_err();
        assert!(err_sh.contains("jarvisd.sh"));

        // Outdated jarvisd.sh without apply_mode
        std::fs::write(dir.join("jarvisd.sh"), "#!/bin/sh\nno_alice_on() { exec \"$D/jarvis-vqe\"; }\n").unwrap();
        let err_no_apply = verify_no_alice_ready_at(&dir, Some("arm64")).unwrap_err();
        assert!(err_no_apply.contains("jarvisd.sh"));

        // Updated jarvisd.sh + matching jarvis-vqe
        std::fs::write(
            dir.join("jarvisd.sh"),
            "#!/bin/sh\napply_mode() { :; }\nno_alice_on() { exec \"$D/jarvis-vqe\"; }\n",
        )
        .unwrap();
        assert!(verify_no_alice_ready_at(&dir, Some("arm64")).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_yio_multichannel_mics_and_computes_7mic_health() {
        fn push_varint(out: &mut Vec<u8>, mut v: u64) {
            while v >= 0x80 {
                out.push((v as u8 & 0x7f) | 0x80);
                v >>= 7;
            }
            out.push(v as u8);
        }
        fn make_channel(ch_type: u64, name: &str, sample: i16, count: usize) -> Vec<u8> {
            let mut ch = Vec::new();
            push_varint(&mut ch, (1 << 3) | 0);
            push_varint(&mut ch, ch_type);
            push_varint(&mut ch, (2 << 3) | 2);
            push_varint(&mut ch, name.len() as u64);
            ch.extend_from_slice(name.as_bytes());
            push_varint(&mut ch, (3 << 3) | 2);
            push_varint(&mut ch, (count * 2) as u64);
            for _ in 0..count {
                ch.extend_from_slice(&sample.to_le_bytes());
            }
            let mut wrap = Vec::new();
            push_varint(&mut wrap, (1 << 3) | 2);
            push_varint(&mut wrap, ch.len() as u64);
            wrap.extend_from_slice(&ch);
            wrap
        }
        fn make_pkt(amps: &[i16; 7], lb_amp: i16) -> Vec<u8> {
            let mut sub = Vec::new();
            for (i, &amp) in amps.iter().enumerate() {
                sub.extend_from_slice(&make_channel(1, &format!("raw_mic_{i}"), amp, 256));
            }
            sub.extend_from_slice(&make_channel(4, "lb_0", lb_amp, 256));
            sub.extend_from_slice(&make_channel(4, "raw_spk_0", 0, 256));
            let mut pkt = Vec::new();
            push_varint(&mut pkt, (158 << 3) | 2);
            push_varint(&mut pkt, sub.len() as u64);
            pkt.extend_from_slice(&sub);
            pkt
        }

        // Healthy 7-mic array with active AUX loopback (lb_0 loud, raw_spk_0 silent)
        let pkt_ok = make_pkt(&[750, 740, 735, 720, 710, 725, 730], 2100);
        let blk_ok = yio_mics::parse_packet_block(&pkt_ok).expect("7-mic block");
        assert_eq!(blk_ok.mics.len(), 7);
        assert!(blk_ok.spk > -30.0, "must pick active lb_0 over muted raw_spk_0: {}", blk_ok.spk);

        let st_ok = yio_mics::status_from_blocks(std::slice::from_ref(&blk_ok), 8).unwrap();
        assert!(st_ok.available && !st_ok.degraded && !st_ok.muted);
        assert_eq!(st_ok.mic_channels, 7);
        assert!(st_ok.mic_health.iter().all(|&h| h >= 0.96), "{:?}", st_ok.mic_health);

        // Capsule #4 degraded (-22 dB below median) -> flagged < 0.5 and degraded = true
        let pkt_bad = make_pkt(&[750, 740, 735, 50, 710, 725, 730], 0);
        let blk_bad = yio_mics::parse_packet_block(&pkt_bad).unwrap();
        let st_bad = yio_mics::status_from_blocks(&[blk_bad], 16).unwrap();
        assert!(st_bad.degraded);
        assert!(st_bad.mic_health[3] < 0.5, "{:?}", st_bad.mic_health);
        assert!(st_bad.mic_health[0] > 0.95);
    }
}
