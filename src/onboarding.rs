//! First-run and wake-word change flow.
//!
//! This state machine only records short clips, checks quality, and prepares
//! detection data in memory. It deliberately has no reference to the Muse
//! flow, launcher, or attachment code, so registration and trial calls can
//! never attach or send audio to Muse.

use crate::wakeword_profile::{
    RecordingOutcome, RecordingQuality, RecordingSession, WakeWordProfileError,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeSetupOrigin {
    FirstRun,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupChoice {
    Default,
    Custom,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WakeSetupStage {
    Choice,
    Recording,
    Trial { choice: SetupChoice, detected: bool },
}

#[derive(Debug, Clone)]
pub struct WakeSetup {
    pub origin: WakeSetupOrigin,
    pub stage: WakeSetupStage,
    pub session: RecordingSession,
    pub last_quality: Option<RecordingQuality>,
    /// Built detection data kept only in memory until "使い始める".
    pub trial_bytes: Option<Vec<u8>>,
}

impl WakeSetup {
    pub fn new(origin: WakeSetupOrigin) -> Self {
        Self {
            origin,
            stage: WakeSetupStage::Choice,
            session: RecordingSession::new(),
            last_quality: None,
            trial_bytes: None,
        }
    }

    pub fn for_rerecord(origin: WakeSetupOrigin) -> Self {
        let mut setup = Self::new(origin);
        setup.start_recording();
        setup
    }

    pub fn for_trial(origin: WakeSetupOrigin, choice: SetupChoice, bytes: Vec<u8>) -> Self {
        let mut setup = Self::new(origin);
        setup.trial_bytes = Some(bytes);
        setup.stage = WakeSetupStage::Trial {
            choice,
            detected: false,
        };
        setup
    }

    pub fn start_recording(&mut self) {
        self.session = RecordingSession::new();
        self.last_quality = None;
        self.trial_bytes = None;
        self.stage = WakeSetupStage::Recording;
    }

    pub fn choose_default_for_trial(&mut self) {
        self.session = RecordingSession::new();
        self.last_quality = None;
        self.trial_bytes = None;
        self.stage = WakeSetupStage::Trial {
            choice: SetupChoice::Default,
            detected: false,
        };
    }

    pub fn add_recording(&mut self, samples: &[f32], sample_rate: u32) -> Option<RecordingOutcome> {
        if self.stage != WakeSetupStage::Recording {
            return None;
        }
        let outcome = self.session.add_recording(samples, sample_rate);
        match &outcome {
            RecordingOutcome::Accepted { quality, .. } | RecordingOutcome::Rejected { quality } => {
                self.last_quality = Some(*quality)
            }
            RecordingOutcome::LimitReached => {}
        }
        Some(outcome)
    }

    pub fn can_try_custom(&self) -> bool {
        self.stage == WakeSetupStage::Recording && self.session.can_finish()
    }

    pub fn can_add_more(&self) -> bool {
        self.stage == WakeSetupStage::Recording && !self.session.is_full()
    }

    /// A custom trial keeps its accepted takes available, so a missed trial
    /// can return to recording without discarding them.
    pub fn can_return_to_custom_recording(&self) -> bool {
        matches!(
            self.stage,
            WakeSetupStage::Trial {
                choice: SetupChoice::Custom,
                ..
            }
        )
    }

    /// Builds the personal detection data in memory and moves to the trial
    /// step. Nothing is written to the profile directory here.
    pub fn prepare_custom_trial(&mut self) -> Result<Vec<u8>, WakeWordProfileError> {
        let bytes = self.session.build_reference_bytes()?;
        self.trial_bytes = Some(bytes.clone());
        self.last_quality = None;
        self.stage = WakeSetupStage::Trial {
            choice: SetupChoice::Custom,
            detected: false,
        };
        Ok(bytes)
    }

    pub fn on_trial_wake(&mut self) -> bool {
        match &mut self.stage {
            WakeSetupStage::Trial { detected, .. } if !*detected => {
                *detected = true;
                true
            }
            _ => false,
        }
    }

    pub fn trial_choice(&self) -> Option<SetupChoice> {
        match self.stage {
            WakeSetupStage::Trial { choice, .. } => Some(choice),
            _ => None,
        }
    }

    pub fn trial_detected(&self) -> bool {
        matches!(self.stage, WakeSetupStage::Trial { detected: true, .. })
    }

    pub fn back_to_recording(&mut self) {
        if matches!(
            self.stage,
            WakeSetupStage::Trial {
                choice: SetupChoice::Custom,
                ..
            }
        ) {
            self.last_quality = None;
            self.trial_bytes = None;
            self.stage = WakeSetupStage::Recording;
        }
    }

    pub fn back_to_choice(&mut self) {
        self.session = RecordingSession::new();
        self.last_quality = None;
        self.trial_bytes = None;
        self.stage = WakeSetupStage::Choice;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wakeword_profile::RecordingVerdict;

    const RATE: u32 = 16_000;

    fn good() -> Vec<f32> {
        let mut samples = vec![0.0f32; 4000];
        let count = 5600;
        for i in 0..count {
            let t = i as f32 / RATE as f32;
            samples.push((t * 520.0 * std::f32::consts::TAU).sin() * 0.2);
        }
        samples.extend(vec![0.0f32; 4000]);
        samples
    }

    fn quiet() -> Vec<f32> {
        let mut samples = vec![0.0f32; 4000];
        for i in 0..5600 {
            let t = i as f32 / RATE as f32;
            samples.push((t * 520.0 * std::f32::consts::TAU).sin() * 0.005);
        }
        samples.extend(vec![0.0f32; 4000]);
        samples
    }

    #[test]
    fn two_choice_setup_records_three_to_eight_valid_takes() {
        let mut setup = WakeSetup::new(WakeSetupOrigin::FirstRun);
        assert_eq!(setup.stage, WakeSetupStage::Choice);
        setup.start_recording();
        assert_eq!(setup.stage, WakeSetupStage::Recording);
        assert!(!setup.can_try_custom());

        // Rejected takes are shown but never counted.
        let rejected = setup.add_recording(&quiet(), RATE).unwrap();
        assert!(matches!(rejected, RecordingOutcome::Rejected { .. }));
        assert_eq!(setup.session.valid_count(), 0);
        assert_eq!(
            setup.last_quality.unwrap().verdict,
            RecordingVerdict::TooQuiet
        );
        assert!(!setup.can_try_custom());
        assert!(setup.prepare_custom_trial().is_err());

        for _ in 0..3 {
            assert!(matches!(
                setup.add_recording(&good(), RATE).unwrap(),
                RecordingOutcome::Accepted { .. }
            ));
        }
        assert!(setup.can_try_custom());
        let bytes = setup.prepare_custom_trial().unwrap();
        assert!(!bytes.is_empty());
        assert!(matches!(
            setup.stage,
            WakeSetupStage::Trial {
                choice: SetupChoice::Custom,
                detected: false
            }
        ));
        assert!(setup.on_trial_wake());
        assert!(!setup.on_trial_wake());
        assert!(setup.trial_detected());

        // Going back keeps accepted takes and allows adding up to eight.
        setup.back_to_recording();
        assert_eq!(setup.session.valid_count(), 3);
        for _ in 3..8 {
            assert!(matches!(
                setup.add_recording(&good(), RATE).unwrap(),
                RecordingOutcome::Accepted { .. }
            ));
        }
        assert!(setup.session.is_full());
        assert!(!setup.can_add_more());
        assert_eq!(
            setup.add_recording(&good(), RATE).unwrap(),
            RecordingOutcome::LimitReached
        );
        assert_eq!(setup.session.valid_count(), 8);
    }

    #[test]
    fn missed_custom_trial_can_return_to_recording_and_keep_takes() {
        let mut setup = WakeSetup::new(WakeSetupOrigin::Settings);
        setup.start_recording();
        for _ in 0..3 {
            assert!(matches!(
                setup.add_recording(&good(), RATE).unwrap(),
                RecordingOutcome::Accepted { .. }
            ));
        }
        setup.prepare_custom_trial().unwrap();
        assert!(!setup.trial_detected());
        assert!(setup.can_return_to_custom_recording());
        assert!(
            !setup.can_try_custom(),
            "recording-only predicate labels trial"
        );

        setup.back_to_recording();
        assert_eq!(setup.stage, WakeSetupStage::Recording);
        assert_eq!(setup.session.valid_count(), 3);
        assert!(setup.can_try_custom());
        assert!(setup.prepare_custom_trial().is_ok());
    }

    #[test]
    fn default_slot_goes_to_trial_without_recording_or_saving() {
        let mut setup = WakeSetup::new(WakeSetupOrigin::FirstRun);
        setup.choose_default_for_trial();
        assert_eq!(
            setup.stage,
            WakeSetupStage::Trial {
                choice: SetupChoice::Default,
                detected: false
            }
        );
        assert!(setup.session.valid_count() == 0);
        assert!(setup.trial_bytes.is_none());
        assert!(setup.on_trial_wake());
        assert!(setup.trial_bytes.is_none());
    }

    #[test]
    fn trial_mode_cannot_record_and_rerecord_starts_fresh() {
        let mut setup = WakeSetup::for_trial(
            WakeSetupOrigin::Settings,
            SetupChoice::Custom,
            vec![1, 2, 3],
        );
        assert!(setup.add_recording(&good(), RATE).is_none());
        assert!(!setup.can_try_custom());
        let rerecord = WakeSetup::for_rerecord(WakeSetupOrigin::Settings);
        assert_eq!(rerecord.stage, WakeSetupStage::Recording);
        assert_eq!(rerecord.origin, WakeSetupOrigin::Settings);
        assert_eq!(rerecord.session.valid_count(), 0);
    }
}
