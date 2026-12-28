use std::collections::HashMap;

use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System};

/// Mức dùng RAM tại một thời điểm, tính bằng byte.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MemorySample {
    /// Theo từng PID được hỏi; tiến trình đã kết thúc thì không có mặt.
    pub processes: HashMap<u32, u64>,
    /// Trình duyệt cùng mọi tiến trình con của nó.
    pub browser_total: u64,
}

/// Đo RAM của các tiến trình trong `pids` và của cả trình duyệt.
///
/// Hàm đọc thông tin mọi tiến trình trên máy nên mất vài mili giây; hãy gọi ở luồng nền.
pub fn sample_memory(pids: &[u32]) -> MemorySample {
    let mut system = match System::new() {
        Ok(system) => system,
        Err(error) => {
            tracing::warn!(%error, "không đo được bộ nhớ");
            return MemorySample::default();
        }
    };
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        false,
        ProcessRefreshKind::nothing().with_memory().without_tasks(),
    );
    let processes = system.processes();
    let own = Pid::from_u32(std::process::id());
    MemorySample {
        processes: pids
            .iter()
            .filter_map(|&pid| Some((pid, footprint(processes.get(&Pid::from_u32(pid))?))))
            .collect(),
        browser_total: processes
            .values()
            .filter(|process| is_descendant(processes, process, own))
            .map(footprint)
            .sum(),
    }
}

fn is_descendant(processes: &HashMap<Pid, Process>, process: &Process, ancestor: Pid) -> bool {
    let mut current = Some(process);
    // Windows dùng lại PID nên quan hệ cha con có thể tạo thành vòng; giới hạn độ sâu.
    for _ in 0..16 {
        match current {
            Some(process) if process.pid() == ancestor => return true,
            Some(process) => current = process.parent().and_then(|pid| processes.get(&pid)),
            None => return false,
        }
    }
    false
}

/// Các tiến trình WebKit dùng chung hàng trăm MB thư viện. PSS chia đều phần dùng chung đó,
/// nên cộng lại mới ra con số đúng; RSS sẽ đếm trùng.
#[cfg(target_os = "linux")]
fn footprint(process: &Process) -> u64 {
    std::fs::read_to_string(format!("/proc/{}/smaps_rollup", process.pid()))
        .ok()
        .and_then(|text| parse_pss(&text))
        .unwrap_or_else(|| process.memory())
}

#[cfg(not(target_os = "linux"))]
fn footprint(process: &Process) -> u64 {
    process.memory()
}

#[cfg(target_os = "linux")]
fn parse_pss(smaps: &str) -> Option<u64> {
    let kilobytes: u64 = smaps
        .lines()
        .find_map(|line| line.strip_prefix("Pss:"))?
        .trim()
        .strip_suffix("kB")?
        .trim()
        .parse()
        .ok()?;
    Some(kilobytes * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_this_process() {
        let own = std::process::id();
        let sample = sample_memory(&[own, u32::MAX - 1]);
        assert_eq!(sample.processes.len(), 1);
        assert!(sample.processes[&own] > 100 * 1024);
        assert!(sample.browser_total >= sample.processes[&own] / 2);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reads_pss_in_bytes() {
        let smaps = "00400000-7ff rollup\nRss:  900 kB\nPss:   12 kB\nPss_Dirty: 1 kB\n";
        assert_eq!(parse_pss(smaps), Some(12 * 1024));
    }
}
