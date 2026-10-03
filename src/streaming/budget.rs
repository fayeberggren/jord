use std::{collections::VecDeque, num::NonZeroUsize, time::Duration};

const HISTORY: usize = 120;
const BASELINE_HISTORY: usize = 16;
const COPY_PROBE_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub(crate) enum PayloadWork {
    None,
    Generation { jobs: NonZeroUsize },
    Copy { bytes: NonZeroUsize },
}

#[derive(Clone, Copy)]
pub(crate) struct FrameCost {
    /// CPU frame work plus the GPU tail after requests finish, excluding waits.
    /// Overlapped drawing is conservatively charged to publication instead.
    pub render_ms: f64,
    /// CPU publication and command recording plus GPU request completion latency.
    pub publication_ms: f64,
    /// GPU payload relocation, generation, or capacity copying, excluding fixed costs.
    pub generation_ms: f64,
    /// Whether this frame submitted a terrain publication or staged capacity copy.
    pub terrain_publication: bool,
    pub work: PayloadWork,
}
impl FrameCost {
    fn baseline_ms(&self) -> f64 {
        self.render_ms
            + if !self.terrain_publication {
                self.generation_ms + self.publication_ms
            } else {
                0.0
            }
    }
}

pub(crate) struct GenerationBudget {
    samples: VecDeque<FrameCost>,
    generation_ms_per_job: VecDeque<f64>,
    copy_ms_per_byte: VecDeque<f64>,
    refresh: Option<Duration>,
    maximum_jobs: usize,
}

impl GenerationBudget {
    pub fn new(maximum_jobs: usize) -> Self {
        assert!(maximum_jobs > 0);
        Self {
            samples: VecDeque::with_capacity(HISTORY),
            generation_ms_per_job: VecDeque::with_capacity(HISTORY),
            copy_ms_per_byte: VecDeque::with_capacity(HISTORY),
            refresh: None,
            maximum_jobs,
        }
    }

    pub fn set_refresh_period(&mut self, refresh: Option<Duration>) {
        self.refresh = refresh.filter(|period| !period.is_zero());
    }

    pub fn observe(&mut self, sample: FrameCost) {
        assert!(
            [
                sample.render_ms,
                sample.publication_ms,
                sample.generation_ms
            ]
            .iter()
            .all(|value| value.is_finite() && *value >= 0.0)
        );
        match sample.work {
            PayloadWork::Copy { bytes } => {
                if self.copy_ms_per_byte.len() == HISTORY {
                    self.copy_ms_per_byte.pop_front();
                }
                self.copy_ms_per_byte
                    .push_back(sample.generation_ms / bytes.get() as f64);
            }
            PayloadWork::None | PayloadWork::Generation { .. } => {
                // Copies must not expire the generation calibration. All other
                // frames advance its original history, including zero-job frames.
                if self.generation_ms_per_job.len() == HISTORY {
                    self.generation_ms_per_job.pop_front();
                }
                let per_job = match sample.work {
                    PayloadWork::Generation { jobs } => sample.generation_ms / jobs.get() as f64,
                    _ => 0.0,
                };
                self.generation_ms_per_job.push_back(per_job);
            }
        }
        if self.samples.len() == HISTORY {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
    }

    pub fn work_percentiles_ms(&self) -> [f64; 2] {
        let mut times: Vec<_> = self
            .samples
            .iter()
            .map(|s| s.render_ms + s.generation_ms + s.publication_ms)
            .collect();
        if times.is_empty() {
            return [0.0; 2];
        }
        times.sort_unstable_by(f64::total_cmp);
        [0.95, 0.99].map(|p| times[(times.len() as f64 * p).ceil() as usize - 1])
    }

    pub fn job_limit(&self) -> usize {
        let Some(available_ms) = self.available_payload_ms() else {
            return 1;
        };
        let per_job = self
            .generation_ms_per_job
            .iter()
            .copied()
            .fold(0.0f64, f64::max);
        if per_job == 0.0 {
            return usize::from(available_ms > 0.0);
        }
        (available_ms / per_job)
            .floor()
            .min(self.maximum_jobs as f64) as usize
    }

    pub fn copy_limit(&self, maximum_bytes: usize) -> usize {
        let per_byte = self.copy_ms_per_byte.iter().copied().fold(0.0f64, f64::max);
        let limit = match self.available_payload_ms() {
            Some(available_ms) if available_ms <= 0.0 => 0,
            Some(available_ms) if per_byte > 0.0 => {
                ((available_ms / per_byte).floor() as usize).min(maximum_bytes)
            }
            _ => maximum_bytes.min(COPY_PROBE_BYTES),
        };
        limit & !3
    }

    fn available_payload_ms(&self) -> Option<f64> {
        if self.samples.is_empty() {
            return None;
        }
        let mut baseline: Vec<_> = self.samples.iter().map(FrameCost::baseline_ms).collect();
        baseline.sort_unstable_by(f64::total_cmp);
        let percentile = |fraction: f64| {
            baseline[((baseline.len() as f64 * fraction).ceil() as usize).saturating_sub(1)]
        };
        let latest = self.samples.back().unwrap();
        // A single recent spike must reduce the next batch even when it lies
        // outside p99. p95 catches sustained pressure; p99 protects the tail.
        let tail = percentile(0.95)
            .max(percentile(0.99))
            .max(latest.baseline_ms());
        let mut recent: Vec<_> = self
            .samples
            .iter()
            .rev()
            .take(BASELINE_HISTORY)
            .map(FrameCost::baseline_ms)
            .collect();
        recent.sort_unstable_by(f64::total_cmp);
        let typical = recent[(recent.len() - 1) / 2];
        let allowance = match self.refresh {
            Some(period) if typical < period.as_secs_f64() * 1000.0 => {
                let period_ms = period.as_secs_f64() * 1000.0;
                // Reserve measured tail variation and 5% of the period where
                // it fits. Near refresh, reserve half the remaining headroom
                // instead of permanently refusing every affordable batch.
                let headroom = (period_ms - tail).max(0.0);
                let margin = (period_ms * 0.05).min(headroom * 0.5);
                (headroom - (tail - typical).max(margin)).max(0.0)
            }
            // payload work / (render + payload work) <= 0.2
            _ => typical * 0.25,
        };
        let mut publication = 0.0f64;
        for sample in &self.samples {
            if sample.terrain_publication {
                let fixed_cost = sample.publication_ms
                    + if matches!(sample.work, PayloadWork::None) {
                        sample.generation_ms
                    } else {
                        0.0
                    };
                publication = publication.max(fixed_cost);
            }
        }
        Some((allowance - publication).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn budget(render_ms: f64, generation_ms: f64) -> GenerationBudget {
        let mut budget = GenerationBudget::new(2048);
        budget.set_refresh_period(Some(Duration::from_secs_f64(1.0 / 300.0)));
        for _ in 0..120 {
            budget.observe(FrameCost {
                render_ms,
                generation_ms,
                publication_ms: 0.1,
                terrain_publication: true,
                work: PayloadWork::Generation {
                    jobs: NonZeroUsize::new(100).unwrap(),
                },
            });
        }
        budget
    }

    #[test]
    fn below_refresh_generation_is_at_most_twenty_percent_of_total_work() {
        let budget = budget(8.0, 1.0);
        let generation = 0.1 + budget.job_limit() as f64 * 0.01;
        assert!(generation / (8.0 + generation) <= 0.2);
        assert_eq!(budget.job_limit(), 190);
    }

    #[test]
    fn stable_near_refresh_frames_allow_work_without_crossing_refresh() {
        let mut budget = GenerationBudget::new(2048);
        budget.set_refresh_period(Some(Duration::from_secs_f64(1.0 / 300.0)));
        for _ in 0..HISTORY {
            budget.observe(FrameCost {
                render_ms: 3.2,
                generation_ms: 0.01,
                publication_ms: 0.005,
                terrain_publication: true,
                work: PayloadWork::Generation {
                    jobs: NonZeroUsize::new(1).unwrap(),
                },
            });
        }
        budget.observe(FrameCost {
            render_ms: 3.2,
            generation_ms: 0.01,
            publication_ms: 0.005,
            terrain_publication: true,
            work: PayloadWork::Copy {
                bytes: NonZeroUsize::new(1024).unwrap(),
            },
        });
        let jobs = budget.job_limit();
        let bytes = budget.copy_limit(1024 * 1024);
        assert!(jobs > 0 && bytes > 0);
        assert!(3.2 + 0.005 + jobs as f64 * 0.01 < 1000.0 / 300.0);
        assert!(3.2 + 0.005 + bytes as f64 * 0.01 / 1024.0 < 1000.0 / 300.0);
    }

    #[test]
    fn above_refresh_uses_spare_time_instead_of_a_twenty_percent_cap() {
        let budget = budget(1.0, 1.0);
        assert!(budget.job_limit() > 100);
        assert!(1.0 + 0.1 + budget.job_limit() as f64 * 0.01 < 1000.0 / 300.0);
    }

    #[test]
    fn p95_p99_and_single_recent_spikes_stop_growth_then_recover() {
        for spikes in [1, 2, 8] {
            let mut budget = budget(1.0, 1.0);
            for _ in 0..spikes {
                budget.observe(FrameCost {
                    render_ms: 4.0,
                    generation_ms: 0.0,
                    publication_ms: 0.0,
                    terrain_publication: false,
                    work: PayloadWork::None,
                });
            }
            assert_eq!(budget.job_limit(), 0);
            for _ in 0..120 {
                budget.observe(FrameCost {
                    render_ms: 1.0,
                    generation_ms: 0.0,
                    publication_ms: 0.0,
                    terrain_publication: false,
                    work: PayloadWork::None,
                });
            }
            assert!(budget.job_limit() > 0);
        }
    }

    #[test]
    fn unknown_refresh_does_not_assume_there_is_spare_vsync_time() {
        let mut budget = budget(1.0, 1.0);
        budget.set_refresh_period(None);
        assert_eq!(budget.job_limit(), 15);
    }

    #[test]
    fn monitor_change_recomputes_headroom() {
        let mut budget = budget(2.0, 1.0);
        let fast_display = budget.job_limit();
        budget.set_refresh_period(Some(Duration::from_secs_f64(1.0 / 165.0)));
        assert!(budget.job_limit() > fast_display);
    }

    #[test]
    fn sustained_slow_rendering_switches_to_twenty_percent_without_waiting_for_old_history() {
        let mut budget = budget(1.0, 1.0);
        for _ in 0..16 {
            budget.observe(FrameCost {
                render_ms: 8.0,
                generation_ms: 0.0,
                publication_ms: 0.0,
                terrain_publication: false,
                work: PayloadWork::None,
            });
        }
        assert_eq!(budget.job_limit(), 190);
    }

    #[test]
    fn fixed_publication_cost_is_paid_once_not_per_generated_page() {
        let mut budget = budget(8.0, 1.0);
        budget.observe(FrameCost {
            render_ms: 8.0,
            generation_ms: 0.01,
            publication_ms: 1.0,
            terrain_publication: true,
            work: PayloadWork::Generation {
                jobs: NonZeroUsize::new(1).unwrap(),
            },
        });
        assert_eq!(budget.job_limit(), 100);
    }

    #[test]
    fn zero_job_publication_and_relocation_pause_the_next_terrain_batch() {
        let mut budget = budget(8.0, 1.0);
        budget.observe(FrameCost {
            render_ms: 8.0,
            publication_ms: 1.5,
            generation_ms: 0.75,
            terrain_publication: true,
            work: PayloadWork::None,
        });
        assert_eq!(budget.job_limit(), 0);
    }

    #[test]
    fn steady_request_pass_without_terrain_publication_remains_render_baseline() {
        let mut budget = budget(8.0, 1.0);
        let sample = FrameCost {
            render_ms: 8.0,
            publication_ms: 1.5,
            generation_ms: 0.75,
            terrain_publication: false,
            work: PayloadWork::None,
        };
        assert_eq!(sample.baseline_ms(), 10.25);
        budget.observe(sample);
        assert_eq!(budget.job_limit(), 190);
    }

    #[test]
    fn generation_spike_reduces_the_next_batch_and_is_included_in_tail_measurements() {
        let mut budget = budget(1.0, 1.0);
        let before = budget.job_limit();
        for _ in 0..2 {
            budget.observe(FrameCost {
                render_ms: 1.0,
                generation_ms: 10.0,
                publication_ms: 0.1,
                terrain_publication: true,
                work: PayloadWork::Generation {
                    jobs: NonZeroUsize::new(100).unwrap(),
                },
            });
        }
        assert!(budget.job_limit() < before / 5);
        assert_eq!(budget.work_percentiles_ms(), [2.1, 11.1]);
    }

    fn copy_sample(render_ms: f64, generation_ms: f64) -> FrameCost {
        FrameCost {
            render_ms,
            generation_ms,
            publication_ms: 0.1,
            terrain_publication: true,
            work: PayloadWork::Copy {
                bytes: NonZeroUsize::new(1024).unwrap(),
            },
        }
    }

    fn copy_budget(render_ms: f64) -> GenerationBudget {
        let mut budget = GenerationBudget::new(2048);
        budget.set_refresh_period(Some(Duration::from_secs_f64(1.0 / 300.0)));
        for _ in 0..HISTORY {
            budget.observe(copy_sample(render_ms, 1.0));
        }
        budget
    }

    #[test]
    fn copy_below_refresh_is_at_most_twenty_percent_of_total_work() {
        let budget = copy_budget(8.0);
        let limit = budget.copy_limit(usize::MAX);
        let copy = 0.1 + limit as f64 / 1024.0;
        assert_eq!(limit, 1944);
        assert!(copy / (8.0 + copy) <= 0.2);
    }

    #[test]
    fn copy_above_refresh_uses_headroom_with_the_same_safety_margin() {
        let budget = copy_budget(1.0);
        let limit = budget.copy_limit(usize::MAX);
        let period_ms = 1000.0 / 300.0;
        assert!(limit > 1024);
        assert!(1.0 + 0.1 + limit as f64 / 1024.0 <= period_ms * 0.95);
    }

    #[test]
    fn copy_probe_and_calibrated_limits_are_bounded_and_word_aligned() {
        let mut budget = GenerationBudget::new(2048);
        assert_eq!(budget.copy_limit(usize::MAX), COPY_PROBE_BYTES);
        assert_eq!(
            budget.copy_limit(COPY_PROBE_BYTES - 1),
            COPY_PROBE_BYTES - 4
        );
        for maximum in [0, 1, 3, 4, 7, 31] {
            assert_eq!(budget.copy_limit(maximum), maximum & !3);
        }
        budget.observe(FrameCost {
            render_ms: 8.0,
            generation_ms: 0.0,
            publication_ms: 0.0,
            terrain_publication: false,
            work: PayloadWork::None,
        });
        assert_eq!(budget.copy_limit(usize::MAX), COPY_PROBE_BYTES);
        budget.observe(copy_sample(8.0, 0.0));
        assert_eq!(budget.copy_limit(usize::MAX), COPY_PROBE_BYTES);
        budget.observe(copy_sample(8.0, 1.0));
        assert_eq!(budget.copy_limit(11), 8);
        assert_eq!(budget.copy_limit(usize::MAX), 1944);

        let mut budget = GenerationBudget::new(2048);
        budget.observe(copy_sample(8.0, 1e-30));
        let maximum = usize::MAX / 2 + 4;
        assert_eq!(budget.copy_limit(maximum), maximum & !3);
    }

    #[test]
    fn copy_spikes_reduce_limits_and_recover_without_hiding_total_work() {
        let mut budget = copy_budget(1.0);
        let before = budget.copy_limit(usize::MAX);
        for _ in 0..2 {
            budget.observe(copy_sample(1.0, 10.0));
        }
        assert!(budget.copy_limit(usize::MAX) < before / 5);
        assert_eq!(budget.work_percentiles_ms(), [2.1, 11.1]);
        for _ in 0..HISTORY {
            budget.observe(copy_sample(1.0, 1.0));
        }
        assert_eq!(budget.copy_limit(usize::MAX), before);
    }

    #[test]
    fn copy_render_tail_spikes_stop_calibrated_batches_and_uncalibrated_probes() {
        for spikes in [1, 2, 8] {
            for mut budget in [copy_budget(1.0), budget(1.0, 1.0)] {
                for _ in 0..spikes {
                    budget.observe(FrameCost {
                        render_ms: 4.0,
                        generation_ms: 0.0,
                        publication_ms: 0.0,
                        terrain_publication: false,
                        work: PayloadWork::None,
                    });
                }
                assert_eq!(budget.copy_limit(usize::MAX), 0);
                for _ in 0..HISTORY {
                    budget.observe(FrameCost {
                        render_ms: 1.0,
                        generation_ms: 0.0,
                        publication_ms: 0.0,
                        terrain_publication: false,
                        work: PayloadWork::None,
                    });
                }
                assert!(budget.copy_limit(usize::MAX) > 0);
            }
        }
    }

    #[test]
    fn copy_fixed_publication_and_none_timestamp_overhead_are_paid_once() {
        let mut budget = copy_budget(8.0);
        budget.observe(FrameCost {
            publication_ms: 1.0,
            ..copy_sample(8.0, 1.0)
        });
        assert_eq!(budget.copy_limit(usize::MAX), 1024);
        budget.observe(FrameCost {
            render_ms: 8.0,
            publication_ms: 1.5,
            generation_ms: 0.75,
            terrain_publication: true,
            work: PayloadWork::None,
        });
        assert_eq!(budget.copy_limit(usize::MAX), 0);
    }

    #[test]
    fn copy_samples_do_not_inflate_or_erase_generation_calibration() {
        let mut budget = budget(8.0, 1.0);
        let before = budget.job_limit();
        for _ in 0..HISTORY * 2 {
            budget.observe(copy_sample(8.0, 100.0));
            assert_eq!(budget.job_limit(), before);
        }
        assert_eq!(budget.copy_limit(usize::MAX), 16);
        for _ in 0..HISTORY {
            budget.observe(FrameCost {
                render_ms: 8.0,
                generation_ms: 0.0,
                publication_ms: 0.0,
                terrain_publication: false,
                work: PayloadWork::None,
            });
        }
        // Legacy non-copy history still expires generation calibration as before.
        assert_eq!(budget.job_limit(), 1);
    }
}
