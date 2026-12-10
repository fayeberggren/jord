use std::{collections::VecDeque, num::NonZeroUsize, time::Duration};

const HISTORY: usize = 120;
const BASELINE_HISTORY: usize = 16;

#[derive(Clone, Copy)]
pub(crate) enum PayloadWork {
    None,
    Generation { jobs: NonZeroUsize },
}

#[derive(Clone, Copy)]
pub(crate) struct FrameCost {
    /// CPU frame work plus the GPU tail after requests finish, excluding waits.
    /// Overlapped drawing is conservatively charged to publication instead.
    pub render_ms: f64,
    /// CPU publication and command recording plus GPU request completion latency.
    pub publication_ms: f64,
    /// GPU payload relocation and generation, excluding fixed publication costs.
    pub generation_ms: f64,
    /// Whether this frame submitted a terrain-worker publication, even with no jobs.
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
    refresh: Option<Duration>,
    maximum_jobs: usize,
}

impl GenerationBudget {
    pub fn new(maximum_jobs: usize) -> Self {
        assert!(maximum_jobs > 0);
        Self {
            samples: VecDeque::with_capacity(HISTORY),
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

    // Time complexity: O(H log H) where H <= HISTORY (120).
    pub fn job_limit(&self) -> usize {
        let Some(available_ms) = self.available_payload_ms() else {
            return 1;
        };
        let per_job = self.recent_or_median(|sample| match sample.work {
            PayloadWork::Generation { jobs } => Some(sample.generation_ms / jobs.get() as f64),
            PayloadWork::None => None,
        });
        if per_job == 0.0 {
            return usize::from(available_ms > 0.0);
        }
        (available_ms / per_job)
            .floor()
            .min(self.maximum_jobs as f64) as usize
    }

    pub fn can_publish(&self) -> bool {
        self.available_payload_ms().is_none_or(|ms| ms > 0.0)
    }

    // Time complexity: O(H log H) where H <= HISTORY (120).
    // Uses the recent window max so spikes throttle immediately, and falls back
    // to the historical median once a spike ages out of BASELINE_HISTORY so a
    // single outlier never stalls generation for the entire 120-frame window.
    fn recent_or_median(&self, mut extract: impl FnMut(&FrameCost) -> Option<f64>) -> f64 {
        let mut recent_max = None::<f64>;
        for sample in self.samples.iter().rev().take(BASELINE_HISTORY) {
            if let Some(value) = extract(sample) {
                recent_max = Some(recent_max.map_or(value, |cur| cur.max(value)));
            }
        }
        if let Some(value) = recent_max {
            return value;
        }
        let mut buf = [0.0f64; HISTORY];
        let mut len = 0;
        for sample in &self.samples {
            if let Some(value) = extract(sample) {
                buf[len] = value;
                len += 1;
            }
        }
        if len == 0 {
            return 0.0;
        }
        let values = &mut buf[..len];
        values.sort_unstable_by(f64::total_cmp);
        values[(len - 1) / 2]
    }

    fn available_payload_ms(&self) -> Option<f64> {
        if self.samples.is_empty() {
            return None;
        }
        let mut baseline_buf = [0.0f64; HISTORY];
        let count = self.samples.len();
        for (dst, sample) in baseline_buf[..count].iter_mut().zip(&self.samples) {
            *dst = sample.baseline_ms();
        }
        let baseline = &mut baseline_buf[..count];
        baseline.sort_unstable_by(f64::total_cmp);
        let percentile = |fraction: f64| {
            baseline[((count as f64 * fraction).ceil() as usize).saturating_sub(1)]
        };
        let latest = self.samples.back().unwrap();
        // A single recent spike must reduce the next batch even when it lies
        // outside p99. Because baseline is sorted ascending, p99 >= p95.
        let tail = percentile(0.99).max(latest.baseline_ms());
        let mut recent_buf = [0.0f64; BASELINE_HISTORY];
        let recent_count = count.min(BASELINE_HISTORY);
        for (dst, sample) in recent_buf[..recent_count]
            .iter_mut()
            .zip(self.samples.iter().rev())
        {
            *dst = sample.baseline_ms();
        }
        let recent = &mut recent_buf[..recent_count];
        recent.sort_unstable_by(f64::total_cmp);
        let typical = recent[(recent_count - 1) / 2];
        let allowance = match self.refresh {
            Some(period) if typical < period.as_secs_f64() * 1000.0 => {
                let period_ms = period.as_secs_f64() * 1000.0;
                // headroom = period_ms - tail already accounts for p99 tail variation
                // above typical; reserve 5% of the period (capped at half headroom).
                let headroom = (period_ms - tail).max(0.0);
                let margin = (period_ms * 0.05).min(headroom * 0.5);
                (headroom - margin).max(0.0)
            }
            // payload work / (render + payload work) <= 0.2
            _ => typical * 0.25,
        };
        let publication = self.recent_or_median(|sample| {
            sample.terrain_publication.then_some(
                sample.publication_ms
                    + if matches!(sample.work, PayloadWork::None) {
                        sample.generation_ms
                    } else {
                        0.0
                    },
            )
        });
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
        let jobs = budget.job_limit();
        assert!(jobs > 0);
        assert!(3.2 + 0.005 + jobs as f64 * 0.01 < 1000.0 / 300.0);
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

    #[test]
    fn can_publish_without_history_or_known_refresh() {
        let mut empty = GenerationBudget::new(2048);
        assert!(empty.can_publish());
        empty.set_refresh_period(Some(Duration::from_secs_f64(1.0 / 300.0)));
        assert!(empty.can_publish());

        let mut measured = budget(8.0, 1.0);
        measured.set_refresh_period(None);
        assert!(measured.can_publish());
    }

    #[test]
    fn can_publish_with_stable_headroom_even_without_a_whole_generation_job() {
        for render_ms in [1.0, 3.2, 8.0] {
            let mut budget = budget(render_ms, 1000.0);
            if render_ms == 3.2 {
                // A smaller fixed publication fits the narrow refresh headroom.
                for _ in 0..HISTORY {
                    budget.observe(FrameCost {
                        render_ms,
                        generation_ms: 1000.0,
                        publication_ms: 0.005,
                        terrain_publication: true,
                        work: PayloadWork::Generation {
                            jobs: NonZeroUsize::new(100).unwrap(),
                        },
                    });
                }
            }
            assert_eq!(budget.job_limit(), 0);
            assert!(budget.can_publish());
        }
    }

    #[test]
    fn can_publish_rejects_fixed_cost_at_or_above_the_allowance() {
        for publication_ms in [2.0, 2.25] {
            let mut budget = budget(8.0, 1.0);
            budget.observe(FrameCost {
                render_ms: 8.0,
                publication_ms,
                generation_ms: 0.0,
                terrain_publication: true,
                work: PayloadWork::None,
            });
            assert!(!budget.can_publish());
        }
        let mut budget = budget(8.0, 1.0);
        budget.observe(FrameCost {
            render_ms: 8.0,
            publication_ms: 1.5,
            generation_ms: 0.75,
            terrain_publication: true,
            work: PayloadWork::None,
        });
        assert!(!budget.can_publish());
    }

    #[test]
    fn can_publish_rejects_latest_p99_and_p95_spikes_then_recovers() {
        for spikes in [1, 2, 8] {
            let mut budget = budget(1.0, 1.0);
            let calm = FrameCost {
                render_ms: 1.0,
                generation_ms: 0.0,
                publication_ms: 0.0,
                terrain_publication: false,
                work: PayloadWork::None,
            };
            for _ in 0..spikes {
                budget.observe(FrameCost {
                    render_ms: 4.0,
                    ..calm
                });
            }
            assert!(!budget.can_publish());
            if spikes > 1 {
                // The last frame is calm; rejection must now come from p99/p95.
                budget.observe(calm);
                assert!(!budget.can_publish());
            }
            for _ in 0..HISTORY {
                budget.observe(calm);
            }
            assert!(budget.can_publish());
        }
    }

    #[test]
    fn single_publication_or_generation_spike_recovers_after_recent_window() {
        let mut budget = budget(8.0, 1.0);
        budget.observe(FrameCost {
            render_ms: 8.0,
            publication_ms: 3.0,
            generation_ms: 0.0,
            terrain_publication: true,
            work: PayloadWork::None,
        });
        assert_eq!(budget.job_limit(), 0);
        assert!(!budget.can_publish());
        for _ in 0..BASELINE_HISTORY {
            budget.observe(FrameCost {
                render_ms: 8.0,
                publication_ms: 0.0,
                generation_ms: 0.0,
                terrain_publication: false,
                work: PayloadWork::None,
            });
        }
        assert!(budget.can_publish());
        assert_eq!(budget.job_limit(), 190);
    }

    #[test]
    fn sub_refresh_tail_variation_does_not_double_subtract_headroom() {
        let mut budget = GenerationBudget::new(2048);
        budget.set_refresh_period(Some(Duration::from_secs_f64(1.0 / 144.0)));
        for _ in 0..HISTORY - 2 {
            budget.observe(FrameCost {
                render_ms: 4.5,
                generation_ms: 0.2,
                publication_ms: 0.05,
                terrain_publication: true,
                work: PayloadWork::Generation {
                    jobs: NonZeroUsize::new(20).unwrap(),
                },
            });
        }
        for _ in 0..2 {
            budget.observe(FrameCost {
                render_ms: 5.8,
                generation_ms: 0.0,
                publication_ms: 0.0,
                terrain_publication: false,
                work: PayloadWork::None,
            });
        }
        // Two frames at 5.8 ms are still well below 6.944 ms (144 Hz); generation
        // must keep running smoothly instead of collapsing to zero.
        assert!(budget.job_limit() > 40);
    }
}
