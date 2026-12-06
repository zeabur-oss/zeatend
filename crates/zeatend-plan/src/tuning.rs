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
use crate::size::{MIB, from_mib, to_mib};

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

    /// The smallest preset of K3s whose `GOMEMLIMIT` is at least `gomemlimit_bytes`; above
    /// [`Self::Large`], a custom one with that limit, in whole MiB, and the budget it needs.
    #[must_use]
    pub fn fitting(gomemlimit_bytes: u64) -> Self {
        [Self::Small, Self::Medium, Self::Large]
            .into_iter()
            .find(|preset| {
                HostTuning::new(Distribution::K3s, *preset).gomemlimit_bytes
                    >= Some(gomemlimit_bytes)
            })
            .unwrap_or_else(|| {
                let gomemlimit_mib = gomemlimit_bytes.div_ceil(MIB);
                Self::Custom {
                    kube_reserved_mib: (gomemlimit_mib * 10).div_ceil(9) + K3S_CONTAINERD_MIB,
                    gomemlimit_mib,
                }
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

/// Serializes a memory preset as the plan and `doctor` show it: the sizes of a custom one in bytes,
/// where the configuration has them in MiB.
///
/// # Errors
///
/// When the serializer fails.
pub fn serialize_preset_in_bytes<S: serde::Serializer>(
    preset: &MemoryPreset,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    #[serde(
        tag = "preset",
        rename_all = "kebab-case",
        rename_all_fields = "camelCase"
    )]
    enum Shown {
        Small,
        Medium,
        Large,
        Custom {
            kube_reserved_bytes: u64,
            gomemlimit_bytes: u64,
        },
    }
    match *preset {
        MemoryPreset::Small => Shown::Small,
        MemoryPreset::Medium => Shown::Medium,
        MemoryPreset::Large => Shown::Large,
        MemoryPreset::Custom {
            kube_reserved_mib,
            gomemlimit_mib,
        } => Shown::Custom {
            kube_reserved_bytes: from_mib(kube_reserved_mib),
            gomemlimit_bytes: from_mib(gomemlimit_mib),
        },
    }
    .serialize(serializer)
}

/// What zeatend sets on a host for memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostTuning {
    /// The kubelet's reserves and eviction thresholds; `None` where zeatend sets none.
    pub kubelet: Option<KubeletReserves>,
    /// The `GOMEMLIMIT` of the server process in bytes; `None` where zeatend sets none.
    pub gomemlimit_bytes: Option<u64>,
    /// The `MemoryHigh` of the server's unit in bytes; `None` where zeatend sets none.
    pub memory_high_bytes: Option<u64>,
}

/// The memory the kubelet keeps from pods. Every field is in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_field_names,
    reason = "the unit is part of the field name in the JSON"
)]
pub struct KubeletReserves {
    /// `system-reserved`: the OS.
    pub system_bytes: u64,
    /// `kube-reserved` on a server: the distribution's own processes. A worker sets none.
    pub kube_bytes: u64,
    /// Below this much available memory the kubelet evicts at once.
    pub eviction_hard_bytes: u64,
    /// Below this much for 30 seconds the kubelet evicts too; `None` turns soft eviction off.
    pub eviction_soft_bytes: Option<u64>,
}

/// The OS at idle.
pub const OS_IDLE_MIB: u64 = 350;
/// The OS at idle, in bytes.
pub const OS_IDLE_BYTES: u64 = from_mib(OS_IDLE_MIB);
/// Twice the kubelet's default of 100Mi, so it evicts before the kernel has to kill.
const EVICTION_HARD_MIB: u64 = 200;
/// Catches memory that grows slowly before it reaches the hard threshold, on a host with room for
/// it.
const EVICTION_SOFT_MIB: u64 = 400;

/// The memory in the `k3s` unit other than `k3s server`: containerd, a shim of about 5 MiB per
/// pod and the kernel's memory, as measured with 110 pods, the kubelet's default most.
const K3S_CONTAINERD_MIB: u64 = 768;
/// The budget of the `large` preset. Its `GOMEMLIMIT`, 2073 MiB, leaves room for a live heap of
/// about 900 MiB. A K3s server with 150 CRDs, 800 watches and 110 pods measured 640 MiB.
const K3S_LARGE_MIB: u64 = 3072;

/// K3s on a host with more than 4 GiB: `k3s server` and containerd at idle, 1530 MiB, and the same
/// figure for `GOMEMLIMIT`, so the reserve and the process agree.
const K3S_MEDIUM: HostTuning = HostTuning {
    kubelet: Some(KubeletReserves {
        system_bytes: from_mib(OS_IDLE_MIB),
        kube_bytes: from_mib(1530),
        eviction_hard_bytes: from_mib(EVICTION_HARD_MIB),
        eviction_soft_bytes: Some(from_mib(EVICTION_SOFT_MIB)),
    }),
    gomemlimit_bytes: Some(from_mib(1530)),
    memory_high_bytes: None,
};

/// K3s on a 2 CPU host with 2 GiB or 4 GiB, as measured. The soft threshold is off: on 2 GiB it
/// would evict pods that fit.
const K3S_SMALL: HostTuning = HostTuning {
    kubelet: Some(KubeletReserves {
        system_bytes: from_mib(OS_IDLE_MIB),
        kube_bytes: from_mib(100),
        eviction_hard_bytes: from_mib(EVICTION_HARD_MIB),
        eviction_soft_bytes: None,
    }),
    gomemlimit_bytes: Some(from_mib(600)),
    memory_high_bytes: None,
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
                    system_bytes: from_mib(OS_IDLE_MIB),
                    kube_bytes: from_mib(Rancher::RKE2_KUBE_RESERVED_MIB),
                    eviction_hard_bytes: from_mib(EVICTION_HARD_MIB),
                    eviction_soft_bytes: Some(from_mib(EVICTION_SOFT_MIB)),
                }),
                gomemlimit_bytes: None,
                memory_high_bytes: None,
            },
            (Distribution::KubeSolo, _) => Self {
                kubelet: None,
                gomemlimit_bytes: Some(from_mib(KUBESOLO_GOMEMLIMIT_MIB)),
                memory_high_bytes: None,
            },
        }
    }

    /// K3s with `budget_mib` MiB for its unit: `kube-reserved` and `MemoryHigh`.
    const fn budget(budget_mib: u64, gomemlimit_mib: u64) -> Self {
        Self {
            kubelet: Some(KubeletReserves {
                system_bytes: from_mib(OS_IDLE_MIB),
                kube_bytes: from_mib(budget_mib),
                eviction_hard_bytes: from_mib(EVICTION_HARD_MIB),
                eviction_soft_bytes: Some(from_mib(EVICTION_SOFT_MIB)),
            }),
            gomemlimit_bytes: Some(from_mib(gomemlimit_mib)),
            memory_high_bytes: Some(from_mib(budget_mib)),
        }
    }

    /// The `Environment=` line of a systemd unit that sets `GOMEMLIMIT`, if there is a limit.
    #[must_use]
    pub fn environment(&self) -> Option<String> {
        self.gomemlimit_bytes
            .map(|bytes| format!("Environment=GOMEMLIMIT={}MiB\n", to_mib(bytes)))
    }

    /// The `[Service]` lines of the server's unit: `GOMEMLIMIT` and `MemoryHigh`.
    #[must_use]
    pub fn service_lines(&self) -> String {
        let high = self
            .memory_high_bytes
            .map(|bytes| format!("MemoryHigh={}M\n", to_mib(bytes)));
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
/// bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoMemory {
    /// `go_gc_heap_live_bytes`: the heap the last collection kept.
    pub live_bytes: u64,
    /// `go_gc_heap_goal_bytes`: the heap size at which the next collection starts.
    pub goal_bytes: u64,
    /// `go_gc_gomemlimit_bytes`.
    pub limit_bytes: u64,
    /// The memory the runtime holds besides heap objects: free and unused heap spans, stacks,
    /// metadata and the like. `GOMEMLIMIT` counts it too.
    pub other_bytes: u64,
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
        let bytes = |name: &str| value(name).map(whole);
        Some(Self {
            live_bytes: bytes("go_gc_heap_live_bytes")?,
            goal_bytes: bytes("go_gc_heap_goal_bytes")?,
            limit_bytes: bytes("go_gc_gomemlimit_bytes")?,
            other_bytes: bytes("go_memory_classes_total_bytes")?
                .saturating_sub(bytes("go_memory_classes_heap_released_bytes")?)
                .saturating_sub(bytes("go_memory_classes_heap_objects_bytes")?),
            limiter_cycle: whole(value("go_gc_limiter_last_enabled_gc_cycle")?),
        })
    }

    /// Whether the limit holds the heap below what `GOGC=100` gives, twice the live heap, or the
    /// GC CPU limiter turned on since the process started.
    #[must_use]
    pub const fn binds(&self) -> bool {
        self.goal_bytes < 2 * self.live_bytes || self.limiter_cycle > 0
    }

    /// The `GOMEMLIMIT` that leaves the heap room to double, with the runtime's other memory, and
    /// is above the limit that binds now.
    #[must_use]
    pub fn needed_bytes(&self) -> u64 {
        (2 * self.live_bytes + self.other_bytes).max(self.limit_bytes + 1)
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
            system_bytes: 350 * MIB,
            kube_bytes: 100 * MIB,
            eviction_hard_bytes: 200 * MIB,
            eviction_soft_bytes: None,
        });
        let standard = Some(KubeletReserves {
            system_bytes: 350 * MIB,
            kube_bytes: 1530 * MIB,
            eviction_hard_bytes: 200 * MIB,
            eviction_soft_bytes: Some(400 * MIB),
        });
        for (gib, kubelet, limit) in [
            (2, small, 600),
            (4, small, 600),
            (8, standard, 1530),
            (16, standard, 1530),
        ] {
            let tuning = HostTuning::new(Distribution::K3s, MemoryPreset::of(reported(gib)));
            assert_eq!(tuning.kubelet, kubelet, "{gib} GiB");
            assert_eq!(tuning.gomemlimit_bytes, Some(limit * MIB), "{gib} GiB");
        }
    }

    #[test]
    fn rke2_keeps_its_reserves_on_every_tier_and_kubesolo_gets_only_gomemlimit() {
        assert_eq!(
            HostTuning::new(Distribution::Rke2, MemoryPreset::Small),
            HostTuning::new(Distribution::Rke2, MemoryPreset::Medium)
        );
        assert_eq!(
            HostTuning::new(Distribution::Rke2, MemoryPreset::Small).gomemlimit_bytes,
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
            let kube = tuning.kubelet.unwrap().kube_bytes;
            assert_eq!(tuning.memory_high_bytes, Some(kube), "{preset:?}");
            let limit = tuning.gomemlimit_bytes.unwrap();
            assert!(
                limit * 10 / 9 + K3S_CONTAINERD_MIB * MIB <= kube,
                "{preset:?}"
            );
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
            assert_eq!(tuning.memory_high_bytes, None, "{preset:?}");
            assert!(!tuning.service_lines().contains("MemoryHigh"), "{preset:?}");
        }
    }

    #[test]
    fn the_fitting_preset_is_the_smallest_whose_limit_holds_the_need() {
        let limit = |preset| {
            HostTuning::new(Distribution::K3s, preset)
                .gomemlimit_bytes
                .unwrap()
        };
        let small = limit(MemoryPreset::Small);
        let medium = limit(MemoryPreset::Medium);
        let large = limit(MemoryPreset::Large);
        assert_eq!(MemoryPreset::fitting(small), MemoryPreset::Small);
        assert_eq!(MemoryPreset::fitting(small + 1), MemoryPreset::Medium);
        assert_eq!(MemoryPreset::fitting(medium + 1), MemoryPreset::Large);
        assert_eq!(MemoryPreset::fitting(large), MemoryPreset::Large);
        let custom = MemoryPreset::fitting(large + 1000 * MIB);
        let tuning = HostTuning::new(Distribution::K3s, custom);
        assert_eq!(tuning.gomemlimit_bytes, Some(large + 1000 * MIB));
        assert!(
            (large + 1000 * MIB) * 10 / 9 + K3S_CONTAINERD_MIB * MIB
                <= tuning.kubelet.unwrap().kube_bytes
        );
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
            (
                memory.live_bytes / MIB,
                memory.goal_bytes / MIB,
                memory.limit_bytes / MIB
            ),
            (1372, 1372, 1530)
        );
        assert!(memory.binds());
        let roomy = GoMemory {
            goal_bytes: 2 * memory.live_bytes + 50 * MIB,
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
