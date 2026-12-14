use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::state::AppState;
use axum::extract::State;
use axum::Json;
use serde::Serialize;
use sysinfo::{Disks, System};

#[derive(Serialize)]
pub struct SystemInfo {
    hostname: String,
    os: crate::osinfo::OsInfo,
    kernel: String,
    uptime_secs: u64,
    load_avg: [f64; 3],
    cpu_count: usize,
    cpu_usage: f32,
    mem_total: u64,
    mem_used: u64,
    swap_total: u64,
    swap_used: u64,
    disk_total: u64,
    disk_used: u64,
    panel_version: &'static str,
}

pub async fn info(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<SystemInfo>> {
    let os = (*st.os).clone();
    let info = tokio::task::spawn_blocking(move || -> anyhow::Result<SystemInfo> {
        let mut sys = System::new()?;
        sys.refresh_memory();
        sys.refresh_cpu_usage();
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
        sys.refresh_cpu_usage();
        let la = System::load_average().ok();
        let disks = Disks::new_with_refreshed_list()?;
        // Prefer the root filesystem.
        let root = disks.iter().find(|d| d.mount_point() == std::path::Path::new("/"));
        let (disk_total, disk_avail) = root.map(|d| (d.total_space(), d.available_space())).unwrap_or((0, 0));
        Ok(SystemInfo {
            hostname: System::host_name().unwrap_or_default(),
            os,
            kernel: System::kernel_version().unwrap_or_default(),
            uptime_secs: System::uptime().unwrap_or(0),
            load_avg: la.map(|l| [l.one, l.five, l.fifteen]).unwrap_or_default(),
            cpu_count: sys.cpus().len(),
            cpu_usage: sys.global_cpu_usage(),
            mem_total: sys.total_memory(),
            mem_used: sys.used_memory(),
            swap_total: sys.total_swap(),
            swap_used: sys.used_swap(),
            disk_total,
            disk_used: disk_total.saturating_sub(disk_avail),
            panel_version: env!("CARGO_PKG_VERSION"),
        })
    })
    .await??;
    Ok(Json(info))
}
