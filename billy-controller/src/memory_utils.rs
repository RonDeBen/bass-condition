/// Memory profiling utilities for ESP32
#[cfg(target_os = "espidf")]
use esp_idf_svc::sys::{
    heap_caps_get_free_size, heap_caps_get_largest_free_block, heap_caps_get_total_size,
    MALLOC_CAP_8BIT,
};

pub struct MemoryInfo {
    pub free_bytes: usize,
    pub largest_block: usize,
    pub used_percentage: f32,
}

impl MemoryInfo {
    #[cfg(target_os = "espidf")]
    pub fn current() -> Self {
        let free = unsafe { heap_caps_get_free_size(MALLOC_CAP_8BIT) };
        let largest = unsafe { heap_caps_get_largest_free_block(MALLOC_CAP_8BIT) };
        let total = unsafe { heap_caps_get_total_size(MALLOC_CAP_8BIT) };
        let used_percentage = used_percentage(free, total);

        MemoryInfo {
            free_bytes: free,
            largest_block: largest,
            used_percentage,
        }
    }

    pub fn used_since(&self, after: &Self) -> usize {
        self.free_bytes.saturating_sub(after.free_bytes)
    }

    #[cfg(target_os = "espidf")]
    pub fn log(&self) {
        log::info!("╔═══════════════════════════════════════╗");
        log::info!("║        MEMORY STATUS                  ║");
        log::info!("╠═══════════════════════════════════════╣");
        log::info!("║ Free:          {:>8} bytes        ║", self.free_bytes);
        log::info!("║ Largest Block: {:>8} bytes        ║", self.largest_block);
        log::info!(
            "║ Used:          {:>7.1}%             ║",
            self.used_percentage
        );
        log::info!("╚═══════════════════════════════════════╝");
    }
}

fn used_percentage(free: usize, total: usize) -> f32 {
    if total == 0 {
        return 0.0;
    }
    (total.saturating_sub(free) as f32 / total as f32) * 100.0
}

/// Test progressively larger allocations to find the practical limit
#[cfg(target_os = "espidf")]
pub fn test_allocation_limits() {
    log::info!("\n🔬 Testing allocation limits...\n");

    let test_sizes = [
        1024,   // 1KB
        2048,   // 2KB
        4096,   // 4KB
        8192,   // 8KB
        16384,  // 16KB
        32768,  // 32KB
        65536,  // 64KB
        131072, // 128KB
    ];

    for size in test_sizes.iter() {
        let mem_before = MemoryInfo::current();

        // Try to allocate
        let allocation = vec![0u8; *size];
        let mem_during = MemoryInfo::current();

        log::info!(
            "✓ Allocated {}KB - Free before: {}KB, Free after: {}KB",
            size / 1024,
            mem_before.free_bytes / 1024,
            mem_during.free_bytes / 1024
        );

        // Drop allocation
        drop(allocation);
        let mem_after = MemoryInfo::current();

        log::info!(
            "  Freed {}KB - Free now: {}KB\n",
            size / 1024,
            mem_after.free_bytes / 1024
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentage_uses_the_actual_heap_capacity() {
        assert_eq!(used_percentage(450_000, 600_000), 25.0);
        assert_eq!(used_percentage(600_000, 600_000), 0.0);
        assert_eq!(used_percentage(0, 600_000), 100.0);
        assert_eq!(used_percentage(0, 0), 0.0);
        assert_eq!(used_percentage(600_001, 600_000), 0.0);
    }

    #[test]
    fn payload_memory_usage_does_not_underflow_when_memory_is_freed() {
        let snapshot = |free_bytes| MemoryInfo {
            free_bytes,
            largest_block: 0,
            used_percentage: 0.0,
        };
        let before = snapshot(450_000);
        assert_eq!(before.used_since(&snapshot(449_000)), 1_000);
        assert_eq!(before.used_since(&snapshot(450_000)), 0);
        assert_eq!(before.used_since(&snapshot(451_000)), 0);
    }
}
