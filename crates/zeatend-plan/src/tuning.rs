//! Host tuning: the memory the kubelet keeps from pods, its eviction thresholds and the
//! `GOMEMLIMIT` of the distribution's process. On K3s, a [`MemoryPreset`] picks the values.
//!
//! The kubelet subtracts `system-reserved`, `kube-reserved` and the hard eviction threshold from
//! the node's memory, and the scheduler places pods only in what is left
//! (<https://kubernetes.io/docs/tasks/administer-cluster/reserve-compute-resources/#node-allocatable>).
//! `GOMEMLIMIT` makes the Go runtime collect garbage and return memory before its heap passes the
//! limit (<https://pkg.go.dev/runtime#hdr-Environment_Variables>); without it, the heap of
//! `k3s server` grows to about twice its live objects.
//!
//! The Go GC guide (<https://go.dev/doc/gc-guide#Suggested_uses>) uses the limit for a program
//! that owns a memory reservation, with 5-10% of headroom for memory the runtime does not track.
//! The `large` and custom presets make `kube-reserved` such a reservation: `MemoryHigh` on the
//! `k3s` unit, which holds `k3s server`, containerd and its shims but not the pods.

use serde::{Deserialize, Serialize};

use crate::cluster::{Distribution, Rancher};

/// The memory preset of a K3s server, `memory.preset` in the configuration. Without one, the
/// host's size picks [`Self::Small`] or [`Self::Medium`]. Other distributions take none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(
    tag = "preset",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    try_from = "MemorySection"
)]
pub enum MemoryPreset {
    /// The default of a host with 4 GiB or less, such as a 2 CPU VM with 2 GiB or 4 GiB.
    Small,
    /// The default of a host with more than 4 GiB.
    Medium,
    /// A control plane with many operators or CRDs.
    Large,
    /// Both values given.
    Custom {
        /// `kube-reserved` and the `MemoryHigh` of the `k3s` unit, in MiB.
        kube_reserved_mib: u64,
        /// The `GOMEMLIMIT` of `k3s server`, in MiB. At most `kube_reserved_mib`.
        gomemlimit_mib: u64,
    },
}

impl MemoryPreset {
    /// The most memory a small host reports. A host with 4 GiB reports a little less, because the
    /// kernel and the firmware keep some.
    pub const SMALL_MAX_MIB: u64 = 4096;

    /// The preset of a host that reports `memory_mib` and has none in its configuration.
    #[must_use]
    pub const fn of(memory_mib: u64) -> Self {
        if memory_mib <= Self::SMALL_MAX_MIB {
            Self::Small
        } else {
            Self::Medium
        }
    }

    /// The smallest preset of K3s whose `GOMEMLIMIT` is at least `gomemlimit_mib`; above
    /// [`Self::Large`], a custom one with that limit and the budget it needs.
    #[must_use]
    pub fn fitting(gomemlimit_mib: u64) -> Self {
        [Self::Small, Self::Medium, Self::Large]
            .into_iter()
            .find(|preset| {
                HostTuning::new(Distribution::K3s, *preset).gomemlimit_mib >= Some(gomemlimit_mib)
            })
            .unwrap_or_else(|| Self::Custom {
                kube_reserved_mib: (gomemlimit_mib * 10).div_ceil(9) + K3S_CONTAINERD_MIB,
                gomemlimit_mib,
            })
    }
}

/// `memory` as the configuration file has it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MemorySection {
    preset: PresetName,
    kube_reserved_mib: Option<u64>,
    gomemlimit_mib: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum PresetName {
    Small,
    Medium,
    Large,
    Custom,
}

impl TryFrom<MemorySection> for MemoryPreset {
    type Error = String;

    fn try_from(section: MemorySection) -> Result<Self, String> {
        let preset = match (
            section.preset,
            section.kube_reserved_mib,
            section.gomemlimit_mib,
        ) {
            (PresetName::Small, None, None) => Self::Small,
            (PresetName::Medium, None, None) => Self::Medium,
            (PresetName::Large, None, None) => Self::Large,
            (PresetName::Custom, Some(kube_reserved_mib), Some(gomemlimit_mib)) => {
                if gomemlimit_mib > kube_reserved_mib {
                    return Err(format!(
                        "gomemlimitMib ({gomemlimit_mib}) is larger than kubeReservedMib \
                         ({kube_reserved_mib}); GOMEMLIMIT is a part of the memory kept for K3s"
                    ));
                }
                Self::Custom {
                    kube_reserved_mib,
                    gomemlimit_mib,
                }
            }
            (PresetName::Custom, ..) => {
                return Err("the custom preset takes kubeReservedMib and gomemlimitMib".to_owned());
            }
            (PresetName::Small | PresetName::Medium | PresetName::Large, ..) => {
                return Err(
                    "only the custom preset takes kubeReservedMib and gomemlimitMib".to_owned(),
                );
            }
        };
        Ok(preset)
    }
}

/// What zeatend sets on a host for memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostTuning {
    /// The kubelet's reserves and eviction thresholds; `None` where zeatend sets none.
    pub kubelet: Option<KubeletReserves>,
    /// The `GOMEMLIMIT` of the server process in MiB; `None` where zeatend sets none.
    pub gomemlimit_mib: Option<u64>,
    /// The `MemoryHigh` of the server's unit in MiB; `None` where zeatend sets none.
    pub memory_high_mib: Option<u64>,
}

/// The memory the kubelet keeps from pods. Every field is in MiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KubeletReserves {
    /// `system-reserved`: the OS.
    pub system: u64,
    /// `kube-reserved` on a server: the distribution's own processes. A worker sets none.
    pub kube: u64,
    /// Below this much available memory the kubelet evicts at once.
    pub eviction_hard: u64,
    /// Below this much for 30 seconds the kubelet evicts too; `None` turns soft eviction off.
    pub eviction_soft: Option<u64>,
}

/// The OS at idle.
pub const OS_IDLE_MIB: u64 = 350;
/// Twice the kubelet's default of 100Mi, so it evicts before the kernel has to kill.
const EVICTION_HARD_MIB: u64 = 200;
/// Catches memory that grows slowly before it reaches the hard threshold, on a host with room for
/// it.
const EVICTION_SOFT_MIB: u64 = 400;

/// The memory in the `k3s` unit other than `k3s server`: containerd, a shim of about 5 MiB per
/// pod and the kernel's memory, as measured with 110 pods, the kubelet's default most.
pub const K3S_CONTAINERD_MIB: u64 = 768;
/// The budget of the `large` preset. Its `GOMEMLIMIT`, 2073 MiB, leaves room for a live heap of
/// about 900 MiB. A K3s server with 150 CRDs, 800 watches and 110 pods measured 640 MiB.
const K3S_LARGE_MIB: u64 = 3072;

/// K3s on a host with more than 4 GiB: `k3s server` and containerd at idle, 1530 MiB, and the same
/// figure for `GOMEMLIMIT`, so the reserve and the process agree.
const K3S_MEDIUM: HostTuning = HostTuning {
    kubelet: Some(KubeletReserves {
        system: OS_IDLE_MIB,
        kube: 1530,
        eviction_hard: EVICTION_HARD_MIB,
        eviction_soft: Some(EVICTION_SOFT_MIB),
    }),
    gomemlimit_mib: Some(1530),
    memory_high_mib: None,
};

/// K3s on a 2 CPU host with 2 GiB or 4 GiB, as measured. The soft threshold is off: on 2 GiB it
/// would evict pods that fit.
const K3S_SMALL: HostTuning = HostTuning {
    kubelet: Some(KubeletReserves {
        system: OS_IDLE_MIB,
        kube: 100,
        eviction_hard: EVICTION_HARD_MIB,
        eviction_soft: None,
    }),
    gomemlimit_mib: Some(600),
    memory_high_mib: None,
};

/// The `GOMEMLIMIT` of `KubeSolo` on a 1 CPU host with 1.5 GiB, as measured.
const KUBESOLO_GOMEMLIMIT_MIB: u64 = 500;

impl HostTuning {
    /// The tuning of `distribution` with `preset`.
    ///
    /// RKE2 runs its control plane as static pods, whose requests the scheduler counts already,
    /// so it keeps the same reserves on every host and gets no `GOMEMLIMIT`. `KubeSolo` gets only
    /// `GOMEMLIMIT`. Neither takes a preset.
    #[must_use]
    pub const fn new(distribution: Distribution, preset: MemoryPreset) -> Self {
        match (distribution, preset) {
            (Distribution::K3s, MemoryPreset::Small) => K3S_SMALL,
            (Distribution::K3s, MemoryPreset::Medium) => K3S_MEDIUM,
            (Distribution::K3s, MemoryPreset::Large) => {
                Self::budget(K3S_LARGE_MIB, (K3S_LARGE_MIB - K3S_CONTAINERD_MIB) * 9 / 10)
            }
            (
                Distribution::K3s,
                MemoryPreset::Custom {
                    kube_reserved_mib,
                    gomemlimit_mib,
                },
            ) => Self::budget(kube_reserved_mib, gomemlimit_mib),
            (Distribution::Rke2, _) => Self {
                kubelet: Some(KubeletReserves {
                    system: OS_IDLE_MIB,
                    kube: Rancher::RKE2_KUBE_RESERVED_MIB,
                    eviction_hard: EVICTION_HARD_MIB,
                    eviction_soft: Some(EVICTION_SOFT_MIB),
                }),
                gomemlimit_mib: None,
                memory_high_mib: None,
            },
            (Distribution::KubeSolo, _) => Self {
                kubelet: None,
                gomemlimit_mib: Some(KUBESOLO_GOMEMLIMIT_MIB),
                memory_high_mib: None,
            },
        }
    }

    /// K3s with `budget` MiB for its unit: `kube-reserved` and `MemoryHigh`.
    const fn budget(budget: u64, gomemlimit_mib: u64) -> Self {
        Self {
            kubelet: Some(KubeletReserves {
                system: OS_IDLE_MIB,
                kube: budget,
                eviction_hard: EVICTION_HARD_MIB,
                eviction_soft: Some(EVICTION_SOFT_MIB),
            }),
            gomemlimit_mib: Some(gomemlimit_mib),
            memory_high_mib: Some(budget),
        }
    }

    /// The `Environment=` line of a systemd unit that sets `GOMEMLIMIT`, if there is a limit.
    #[must_use]
    pub fn environment(&self) -> Option<String> {
        self.gomemlimit_mib
            .map(|mib| format!("Environment=GOMEMLIMIT={mib}MiB\n"))
    }

    /// The `[Service]` lines of the server's unit: `GOMEMLIMIT` and `MemoryHigh`.
    #[must_use]
    pub fn service_lines(&self) -> String {
        let high = self
            .memory_high_mib
            .map(|mib| format!("MemoryHigh={mib}M\n"));
        [self.environment(), high].into_iter().flatten().collect()
    }
}

/// A metric value as a whole number; 0 for a negative one.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the casts saturate, and these metrics are sizes and counts far below 2^64"
)]
const fn whole(value: f64) -> u64 {
    value as u64
}

/// The garbage collector of `k3s server`, from the `/metrics` of its API server. Every size is in
/// MiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoMemory {
    /// `go_gc_heap_live_bytes`: the heap the last collection kept.
    pub live_mib: u64,
    /// `go_gc_heap_goal_bytes`: the heap size at which the next collection starts.
    pub goal_mib: u64,
    /// `go_gc_gomemlimit_bytes`.
    pub limit_mib: u64,
    /// The memory the runtime holds besides heap objects: free and unused heap spans, stacks,
    /// metadata and the like. `GOMEMLIMIT` counts it too.
    pub other_mib: u64,
    /// `go_gc_limiter_last_enabled_gc_cycle`: the last collection in which the GC CPU limiter
    /// turned on; 0 when it never did since the process started.
    pub limiter_cycle: u64,
}

impl GoMemory {
    /// Reads the metrics of the Prometheus text format; `None` when one is missing.
    #[must_use]
    pub fn parse(metrics: &str) -> Option<Self> {
        let value = |name: &str| -> Option<f64> {
            metrics.lines().find_map(|line| {
                let (key, value) = line.split_once(' ')?;
                (key == name).then(|| value.trim().parse().ok())?
            })
        };
        let mib = |name: &str| value(name).map(|bytes| whole(bytes / f64::from(1 << 20)));
        Some(Self {
            live_mib: mib("go_gc_heap_live_bytes")?,
            goal_mib: mib("go_gc_heap_goal_bytes")?,
            limit_mib: mib("go_gc_gomemlimit_bytes")?,
            other_mib: mib("go_memory_classes_total_bytes")?
                .saturating_sub(mib("go_memory_classes_heap_released_bytes")?)
                .saturating_sub(mib("go_memory_classes_heap_objects_bytes")?),
            limiter_cycle: whole(value("go_gc_limiter_last_enabled_gc_cycle")?),
        })
    }

    /// Whether the limit holds the heap below what `GOGC=100` gives, twice the live heap, or the
    /// GC CPU limiter turned on since the process started.
    #[must_use]
    pub const fn binds(&self) -> bool {
        self.goal_mib < 2 * self.live_mib || self.limiter_cycle > 0
    }

    /// The `GOMEMLIMIT` that leaves the heap room to double, with the runtime's other memory, and
    /// is above the limit that binds now.
    #[must_use]
    pub fn needed_mib(&self) -> u64 {
        (2 * self.live_mib + self.other_mib).max(self.limit_mib + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024;

    /// What a host sold with `gib` GiB reports in `/proc/meminfo`: a little less.
    const fn reported(gib: u64) -> u64 {
        gib * GIB - 100
    }

    #[test]
    fn hosts_with_up_to_4_gib_are_small() {
        assert_eq!(MemoryPreset::of(reported(2)), MemoryPreset::Small);
        assert_eq!(MemoryPreset::of(reported(4)), MemoryPreset::Small);
        assert_eq!(MemoryPreset::of(4 * GIB), MemoryPreset::Small);
        assert_eq!(MemoryPreset::of(reported(8)), MemoryPreset::Medium);
        assert_eq!(MemoryPreset::of(reported(16)), MemoryPreset::Medium);
    }

    #[test]
    fn k3s_at_2_4_8_and_16_gib() {
        let small = Some(KubeletReserves {
            system: 350,
            kube: 100,
            eviction_hard: 200,
            eviction_soft: None,
        });
        let standard = Some(KubeletReserves {
            system: 350,
            kube: 1530,
            eviction_hard: 200,
            eviction_soft: Some(400),
        });
        for (gib, kubelet, limit) in [
            (2, small, 600),
            (4, small, 600),
            (8, standard, 1530),
            (16, standard, 1530),
        ] {
            let tuning = HostTuning::new(Distribution::K3s, MemoryPreset::of(reported(gib)));
            assert_eq!(tuning.kubelet, kubelet, "{gib} GiB");
            assert_eq!(tuning.gomemlimit_mib, Some(limit), "{gib} GiB");
        }
    }

    #[test]
    fn rke2_keeps_its_reserves_on_every_tier_and_kubesolo_gets_only_gomemlimit() {
        assert_eq!(
            HostTuning::new(Distribution::Rke2, MemoryPreset::Small),
            HostTuning::new(Distribution::Rke2, MemoryPreset::Medium)
        );
        assert_eq!(
            HostTuning::new(Distribution::Rke2, MemoryPreset::Small).gomemlimit_mib,
            None
        );
        for tier in [MemoryPreset::Small, MemoryPreset::Medium] {
            let solo = HostTuning::new(Distribution::KubeSolo, tier);
            assert_eq!(solo.kubelet, None);
            assert_eq!(
                solo.environment().as_deref(),
                Some("Environment=GOMEMLIMIT=500MiB\n")
            );
        }
    }

    #[test]
    fn large_and_custom_make_kube_reserved_the_units_memory_high() {
        for preset in [
            MemoryPreset::Large,
            MemoryPreset::Custom {
                kube_reserved_mib: 4051,
                gomemlimit_mib: 2954,
            },
        ] {
            let tuning = HostTuning::new(Distribution::K3s, preset);
            let kube = tuning.kubelet.unwrap().kube;
            assert_eq!(tuning.memory_high_mib, Some(kube), "{preset:?}");
            let limit = tuning.gomemlimit_mib.unwrap();
            assert!(limit * 10 / 9 + K3S_CONTAINERD_MIB <= kube, "{preset:?}");
        }
        assert_eq!(
            HostTuning::new(
                Distribution::K3s,
                MemoryPreset::Custom {
                    kube_reserved_mib: 4051,
                    gomemlimit_mib: 2954,
                },
            )
            .service_lines(),
            "Environment=GOMEMLIMIT=2954MiB\nMemoryHigh=4051M\n"
        );
        for preset in [MemoryPreset::Small, MemoryPreset::Medium] {
            let tuning = HostTuning::new(Distribution::K3s, preset);
            assert_eq!(tuning.memory_high_mib, None, "{preset:?}");
            assert!(!tuning.service_lines().contains("MemoryHigh"), "{preset:?}");
        }
    }

    #[test]
    fn the_fitting_preset_is_the_smallest_whose_limit_holds_the_need() {
        let limit = |preset| {
            HostTuning::new(Distribution::K3s, preset)
                .gomemlimit_mib
                .unwrap()
        };
        let small = limit(MemoryPreset::Small);
        let medium = limit(MemoryPreset::Medium);
        let large = limit(MemoryPreset::Large);
        assert_eq!(MemoryPreset::fitting(small), MemoryPreset::Small);
        assert_eq!(MemoryPreset::fitting(small + 1), MemoryPreset::Medium);
        assert_eq!(MemoryPreset::fitting(medium + 1), MemoryPreset::Large);
        assert_eq!(MemoryPreset::fitting(large), MemoryPreset::Large);
        let custom = MemoryPreset::fitting(large + 1000);
        let tuning = HostTuning::new(Distribution::K3s, custom);
        assert_eq!(tuning.gomemlimit_mib, Some(large + 1000));
        assert!((large + 1000) * 10 / 9 + K3S_CONTAINERD_MIB <= tuning.kubelet.unwrap().kube);
    }

    /// Metrics of `k3s server` v1.37.2 with 339 CRDs, 800 watches and `GOMEMLIMIT=1530MiB`.
    const BINDING_METRICS: &str = "\
# HELP go_gc_heap_live_bytes Heap memory occupied by live objects that were marked by the previous GC.
# TYPE go_gc_heap_live_bytes gauge
go_gc_heap_live_bytes 1.438646272e+09
go_gc_heap_goal_bytes 1.438646272e+09
go_gc_gomemlimit_bytes 1.604321280e+09
go_gc_limiter_last_enabled_gc_cycle 1215
go_memory_classes_heap_free_bytes 1.2e+07
go_memory_classes_heap_objects_bytes 1.5e+09
go_memory_classes_heap_released_bytes 2.0e+07
go_memory_classes_heap_unused_bytes 9.0e+07
go_memory_classes_total_bytes 1.844e+09
";

    #[test]
    fn a_limit_below_twice_the_live_heap_binds() {
        let memory = GoMemory::parse(BINDING_METRICS).unwrap();
        assert_eq!(
            (memory.live_mib, memory.goal_mib, memory.limit_mib),
            (1372, 1372, 1530)
        );
        assert!(memory.binds());
        let roomy = GoMemory {
            goal_mib: 2 * memory.live_mib + 50,
            limiter_cycle: 0,
            ..memory
        };
        assert!(!roomy.binds());
        assert!(
            GoMemory {
                limiter_cycle: 7,
                ..roomy
            }
            .binds()
        );
        assert_eq!(GoMemory::parse("go_goroutines 10\n"), None);
    }
}
