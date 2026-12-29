//! Volatile speaker reference. Background probes must never enroll a voice or extend its lease.
use super::{
    FocusPurpose, SpeakerQuery, TARGET_RATE, Verdict, WINDOW_SAMPLES, dot, normalize, trim_silence,
};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, Instant};

const LEASE: Duration = Duration::from_secs(90);
const WAIT: Duration = Duration::from_secs(12);

// Cover the tail with a full, overlapping window rather than discarding a short final speaker change.
fn windows_of(samples: &[f32]) -> impl Iterator<Item = std::borrow::Cow<'_, [f32]>> {
    let tail = samples.len() % WINDOW_SAMPLES;
    let extra = if samples.len() > WINDOW_SAMPLES && tail != 0 {
        samples
            .last_chunk::<WINDOW_SAMPLES>()
            .map(|w| std::borrow::Cow::Borrowed(w.as_slice()))
    } else {
        None
    };
    let main = if extra.is_some() {
        samples.split_at(samples.len().saturating_sub(tail)).0
    } else {
        samples
    };
    super::windows_of(main).chain(extra)
}

#[derive(Default, Clone)]
pub(super) struct Focus(Option<(std::sync::Arc<[f32]>, Instant)>);

impl Focus {
    pub(super) fn owner(profile: impl Into<std::sync::Arc<[f32]>>) -> Self {
        Self(Some((profile.into(), Instant::now())))
    }

    pub(super) fn expire(&mut self, now: Instant) {
        if self
            .0
            .as_ref()
            .is_some_and(|(_, last)| now.saturating_duration_since(*last) >= LEASE)
        {
            self.0 = None;
        }
    }

    pub(super) fn hold(&mut self, now: Instant) {
        self.expire(now);
        if let Some((_, last)) = &mut self.0 {
            *last = now;
        }
    }

    fn compare(
        &mut self,
        mut windows: impl Iterator<Item = Option<Vec<f32>>>,
        threshold: f32,
        enroll: bool,
        now: Instant,
    ) -> Verdict {
        self.expire(now);
        if !threshold.is_finite() || !(0.0 < threshold && threshold <= 1.0) {
            return Verdict::Unverified("недопустимый порог сходства");
        }
        if !enroll && self.0.is_none() {
            return Verdict::NoProfile;
        }
        let Some(Some(first)) = windows.next() else {
            return Verdict::Unverified("не удалось выделить голос");
        };
        let anchor = self
            .0
            .as_ref()
            .map_or(first.as_slice(), |(v, _)| v.as_ref());
        let compare = |v: &[f32]| {
            if v.len() != anchor.len() || !(0.99..=1.01).contains(&dot(v, v)) {
                Verdict::Unverified("нечёткий голос")
            } else if dot(anchor, v) >= threshold {
                Verdict::Owner
            } else {
                Verdict::Stranger
            }
        };
        let initial = compare(&first);
        if initial != Verdict::Owner {
            return initial;
        }
        for window in windows {
            let Some(v) = window else {
                return Verdict::Unverified("часть фразы не распознана");
            };
            let verdict = compare(&v);
            if verdict != Verdict::Owner {
                return verdict;
            }
        }
        if enroll {
            // Never adapt the reference to a later speaker, even one just above threshold.
            self.0.get_or_insert_with(|| (first.into(), now)).1 = now;
        }
        Verdict::Owner
    }

    pub(super) fn verify(
        &mut self,
        embed: impl FnMut(&[f32]) -> Option<Vec<f32>>,
        samples: &[f32],
        threshold: f32,
        enroll: bool,
    ) -> Verdict {
        self.verify_voice(
            embed,
            samples,
            threshold,
            enroll,
            FocusPurpose::PushToTalk,
            None,
        )
    }

    pub(super) fn verify_voice(
        &mut self,
        mut embed: impl FnMut(&[f32]) -> Option<Vec<f32>>,
        samples: &[f32],
        threshold: f32,
        enroll: bool,
        purpose: FocusPurpose,
        profile: Option<&[f32]>,
    ) -> Verdict {
        let voiced = trim_silence(samples, TARGET_RATE);
        // Wake words and «стоп» often last less than the profile recording minimum.
        // Still require a usable embedding in the same padded three-second domain.
        let minimum = match purpose {
            FocusPurpose::PushToTalk => TARGET_RATE * 4 / 5,
            FocusPurpose::Activation | FocusPurpose::Command => TARGET_RATE * 2 / 5,
        };
        if voiced.len() < minimum || !voiced.iter().any(|v| v.abs() > 0.001) {
            return Verdict::Unverified("слишком короткая или тихая фраза");
        }
        // A permanent profile is an additional constraint, never a substitute
        // for the session anchor. Extract each expensive frame only once.
        let mut mismatch = false;
        let frames = windows_of(voiced).map(|w| {
            let v = normalize(&embed(&w)?);
            if let Some(owner) = profile
                && (owner.len() != v.len() || !(threshold..=1.01).contains(&dot(owner, &v)))
            {
                mismatch = true;
                return None;
            }
            Some(v)
        });
        let verdict = self.compare(frames, threshold, enroll, Instant::now());
        if mismatch { Verdict::Stranger } else { verdict }
    }
}

/// Called on a recognition worker, never on the UI or microphone thread.
pub fn check_focus(
    tx: &SyncSender<SpeakerQuery>,
    samples: &[f32],
    threshold: f32,
    require_owner: bool,
) -> Result<(), String> {
    check(
        tx,
        samples,
        threshold,
        require_owner,
        FocusPurpose::PushToTalk,
    )
}

pub(crate) fn check_command(
    tx: &SyncSender<SpeakerQuery>,
    samples: &[f32],
    threshold: f32,
    require_owner: bool,
) -> Result<(), String> {
    check(tx, samples, threshold, require_owner, FocusPurpose::Command)
}

fn check(
    tx: &SyncSender<SpeakerQuery>,
    samples: &[f32],
    threshold: f32,
    require_owner: bool,
    purpose: FocusPurpose,
) -> Result<(), String> {
    // Rendezvous: the worker commits enrollment only if the caller receives the verdict.
    let (reply, rx) = sync_channel(0);
    tx.try_send(SpeakerQuery::Focus {
        samples: samples.to_vec(),
        threshold,
        require_owner,
        purpose,
        reply,
        started: Instant::now(),
    })
    .map_err(|_| "Проверка голоса занята или недоступна. Повторите фразу.".to_owned())?;
    match rx.recv_timeout(WAIT) {
        Ok(Verdict::Owner) => Ok(()),
        Ok(Verdict::Stranger) => Err("Другой голос. Команда пропущена.".into()),
        Ok(Verdict::NoProfile) if !require_owner => {
            Err("Снова произнесите фразу активации.".into())
        }
        Ok(Verdict::NoProfile) => Err("Нет записанных образцов владельца.".into()),
        Ok(Verdict::Unavailable(msg) | Verdict::Unverified(msg)) => {
            Err(format!("Голос не подтверждён: {msg}."))
        }
        Err(_) => Err(
            "Проверка голоса не ответила. Повторите фразу или отключите «Один собеседник».".into(),
        ),
    }
}

pub(super) fn timed_out(started: Instant) -> bool {
    started.elapsed() >= WAIT
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_verified_commands_extend_focus() {
        let mut focus = Focus::default();
        let a = Some(vec![1., 0.]);
        let b = Some(vec![0., 1.]);
        let now = Instant::now();
        assert_eq!(
            focus.compare([a.clone()].into_iter(), 0.6, false, now),
            Verdict::NoProfile
        );
        assert_eq!(
            focus.compare([a.clone()].into_iter(), 0.6, true, now),
            Verdict::Owner
        );
        let later = now + Duration::from_secs(70);
        assert_eq!(
            focus.compare([a.clone(), b.clone()].into_iter(), 0.6, true, later),
            Verdict::Stranger
        );
        assert_eq!(
            focus.compare([a].into_iter(), 0.6, false, later),
            Verdict::Owner
        );
        assert_eq!(
            focus.compare([b].into_iter(), 0.6, true, now + LEASE),
            Verdict::Owner
        );
    }
    #[test]
    fn locked_commands_cannot_enroll_or_renew_but_playback_holds_the_anchor() {
        let mut focus = Focus::default();
        let now = Instant::now();
        let owner = || [Some(vec![1., 0.])].into_iter();
        let other = || [Some(vec![0., 1.])].into_iter();
        assert_eq!(focus.compare(owner(), 0.6, false, now), Verdict::NoProfile);
        assert_eq!(focus.compare(owner(), 0.6, true, now), Verdict::Owner);
        focus.hold(now + LEASE / 2);
        assert_eq!(
            focus.compare(other(), 0.6, true, now + LEASE),
            Verdict::Stranger
        );
        assert_eq!(
            focus.compare(owner(), 0.6, false, now + LEASE),
            Verdict::Owner
        );
        focus.hold(now + LEASE * 2);
        assert_eq!(
            focus.compare(other(), 0.6, false, now + LEASE * 2),
            Verdict::NoProfile
        );
    }

    #[test]
    fn invalid_or_mixed_samples_never_enroll() {
        let mut focus = Focus::default();
        for data in [
            vec![None],
            vec![Some(vec![f32::NAN])],
            vec![Some(vec![0.])],
            vec![Some(vec![1., 0.]), Some(vec![0., 1.])],
        ] {
            assert_ne!(
                focus.compare(data.into_iter(), 0.6, true, Instant::now()),
                Verdict::Owner
            );
            assert!(focus.0.is_none());
        }
    }
    #[test]
    fn focus_checks_the_end_of_a_long_phrase() {
        let mut samples = vec![0.; super::super::WINDOW_SAMPLES + TARGET_RATE];
        *samples.last_mut().unwrap() = 1.;
        let last = windows_of(&samples).last().unwrap();
        assert_eq!(last.last(), Some(&1.));
    }
    #[test]
    fn short_activation_is_fixed_and_owner_profile_is_additional() {
        let mut gate = Focus::default();
        let samples = vec![0.2; TARGET_RATE / 2];
        let mut check = |voice: [f32; 2], purpose| {
            gate.verify_voice(
                |_| Some(voice.to_vec()),
                &samples,
                0.6,
                purpose == FocusPurpose::Activation,
                purpose,
                Some(&[1., 0.]),
            )
        };
        assert_eq!(check([0., 1.], FocusPurpose::Activation), Verdict::Stranger);
        assert_eq!(check([0.8, 0.6], FocusPurpose::Command), Verdict::NoProfile);
        assert_eq!(check([0.8, 0.6], FocusPurpose::Activation), Verdict::Owner);
        assert_eq!(check([0.8, -0.6], FocusPurpose::Command), Verdict::Stranger);
        assert_eq!(check([0.8, 0.6], FocusPurpose::Command), Verdict::Owner);
    }

    #[test]
    fn permanent_owner_cannot_authorize_another_speakers_tail() {
        let mut gate = Focus::owner(vec![1., 0.]);
        let mixed = [Some(vec![1., 0.]), Some(vec![0., 1.])];
        assert_eq!(
            gate.compare(mixed.into_iter(), 0.6, false, Instant::now()),
            Verdict::Stranger
        );
    }
    #[test]
    fn missing_owner_or_pipeline_never_authorizes_a_command() {
        for verdict in [Verdict::NoProfile, Verdict::Unavailable("нет модели")] {
            let (tx, rx) = sync_channel(1);
            let worker = std::thread::spawn(move || {
                let SpeakerQuery::Focus {
                    require_owner,
                    reply,
                    ..
                } = rx.recv().unwrap()
                else {
                    panic!("wrong request")
                };
                assert!(require_owner);
                reply.send(verdict).unwrap();
            });
            assert!(check_focus(&tx, &[0.5], 0.6, true).is_err());
            worker.join().unwrap();
        }
    }
    #[test]
    fn disconnected_worker_rejects_commands() {
        let (tx, rx) = sync_channel(1);
        drop(rx);
        assert!(check_focus(&tx, &[0.5], 0.6, false).is_err());
    }
}
