//! Input-only, shared binding definitions. Chords are unordered key sets;
//! sequences consist of one or two chords, with no timing requirement.
use std::collections::{BTreeMap, BTreeSet};

pub const DEFAULT_BINDINGS: &str = include_str!("../keybinds.json");
type Chord = Vec<String>;

fn chord(keys: impl IntoIterator<Item = impl AsRef<str>>) -> Chord {
    keys.into_iter()
        .map(|k| k.as_ref().to_ascii_uppercase())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub struct Keybinds {
    bindings: BTreeMap<String, Vec<Chord>>,
    pending: Option<Chord>,
}

impl Default for Keybinds {
    fn default() -> Self {
        Self::parse(DEFAULT_BINDINGS).expect("valid default keybinds")
    }
}

impl Keybinds {
    /// Both clients read the same editable file from the working directory.
    /// The compiled defaults keep standalone binaries usable.
    pub fn configured_json() -> Result<String, String> {
        let json = match std::fs::read_to_string("keybinds.json") {
            Ok(json) => json,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => DEFAULT_BINDINGS.into(),
            Err(e) => return Err(e.to_string()),
        };
        Self::merge_json(&json)
    }

    fn merge_json(json: &str) -> Result<String, String> {
        let mut merged: BTreeMap<String, Vec<Chord>> =
            serde_json::from_str(DEFAULT_BINDINGS).map_err(|e| e.to_string())?;
        let overrides: BTreeMap<String, Vec<Chord>> =
            serde_json::from_str(json).map_err(|e| e.to_string())?;
        merged.extend(overrides);
        let parsed = Self::parse(&serde_json::to_string(&merged).map_err(|e| e.to_string())?)?;
        serde_json::to_string(&parsed.bindings).map_err(|e| e.to_string())
    }

    pub fn load() -> Result<Self, String> {
        Self::parse(&Self::configured_json()?)
    }

    pub fn parse(json: &str) -> Result<Self, String> {
        let mut bindings: BTreeMap<String, Vec<Chord>> =
            serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut seen = BTreeSet::new();
        for (action, sequence) in &mut bindings {
            if !(1..=2).contains(&sequence.len()) || sequence.iter().any(Vec::is_empty) {
                return Err(format!("invalid sequence: {action}"));
            }
            for keys in sequence.iter_mut() {
                *keys = chord(keys.iter());
            }
            if !seen.insert(sequence.clone()) {
                return Err(format!("duplicate binding: {action}"));
            }
        }
        Ok(Self {
            bindings,
            pending: None,
        })
    }

    /// Select the most specific configured chord containing a newly pressed
    /// key. Unrelated held non-modifier keys do not alter a simple chord.
    pub fn event_chord(&self, key: &str, down: &BTreeSet<String>) -> Vec<String> {
        let modifier = |k: &str| matches!(k, "CTRL" | "SHIFT" | "ALT" | "META");
        let matches = |keys: &Chord| {
            keys.iter().any(|k| k == key)
                && keys.iter().all(|k| k == key || down.contains(k))
                && down
                    .iter()
                    .filter(|k| modifier(k))
                    .all(|k| keys.contains(k))
        };
        if let Some(keys) = self
            .bindings
            .values()
            .flatten()
            .filter(|keys| matches(keys))
            .max_by(|a, b| a.len().cmp(&b.len()).then_with(|| b.cmp(a)))
        {
            return keys.clone();
        }
        chord(
            down.iter()
                .filter(|k| modifier(k))
                .map(String::as_str)
                .chain([key]),
        )
    }

    /// A matching second chord takes precedence over a standalone binding.
    /// On mismatch, clear the old prefix and handle the new chord normally.
    pub fn press(&mut self, keys: impl IntoIterator<Item = impl AsRef<str>>) -> Option<String> {
        let keys = chord(keys);
        if keys.is_empty() {
            return None;
        }
        if let Some(first) = self.pending.take() {
            if let Some((action, _)) = self
                .bindings
                .iter()
                .find(|(_, seq)| seq.len() == 2 && seq[0] == first && seq[1] == keys)
            {
                return Some(action.clone());
            }
        }
        if self
            .bindings
            .values()
            .any(|seq| seq.len() == 2 && seq[0] == keys)
        {
            self.pending = Some(keys.clone());
        }
        self.bindings
            .iter()
            .find(|(_, seq)| seq.len() == 1 && seq[0] == keys)
            .map(|(action, _)| action.clone())
    }

    pub fn reset(&mut self) {
        self.pending = None;
    }
    pub fn waiting(&self) -> bool {
        self.pending.is_some()
    }
    pub fn prefix(&self) -> String {
        self.pending
            .as_ref()
            .map_or_else(String::new, |c| c.join("+"))
    }

    /// Continuous input (camera, painting) is read independently of sequences.
    pub fn held(&self, action: &str, down: &BTreeSet<String>) -> bool {
        self.bindings
            .get(action)
            .is_some_and(|seq| seq.len() == 1 && seq[0].iter().all(|key| down.contains(key)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_override_keeps_unmentioned_defaults() {
        let merged = Keybinds::merge_json(r#"{"stop":[["X"]]}"#).unwrap();
        let mut k = Keybinds::parse(&merged).unwrap();
        assert_eq!(k.press(["X"]).as_deref(), Some("stop"));
        assert_eq!(k.press(["E"]), None);
        assert_eq!(k.press(["LMB"]).as_deref(), Some("select"));
        assert_eq!(k.press(["RMB"]).as_deref(), Some("order"));
    }

    #[test]
    fn sequential_chords_take_precedence_and_mismatch_resets() {
        let mut k = Keybinds::default();
        assert_eq!(k.press(["A"]), None);
        assert!(k.waiting());
        assert_eq!(k.press(["LMB"]).as_deref(), Some("attack_move"));
        assert!(!k.waiting());
        assert_eq!(k.press(["RMB"]).as_deref(), Some("order"));
        k.press(["A"]);
        assert_eq!(k.press(["RMB"]).as_deref(), Some("order"));
        assert!(!k.waiting());
        assert_eq!(k.press(["RMB"]).as_deref(), Some("order"));
        k.press(["A"]);
        assert_eq!(
            k.press(["LMB", "shift"]).as_deref(),
            Some("attack_move_queue")
        );
        assert_eq!(k.press(["1", "ctrl"]).as_deref(), Some("bind_group_1"));
    }

    #[test]
    fn direct_and_prefix_match_together_and_mismatch_restarts() {
        let mut k = Keybinds::parse(r#"{"one":[["A"]],"two":[["A"],["B"]],"three":[["C"],["D"]]}"#)
            .unwrap();
        assert_eq!(k.press(["A"]).as_deref(), Some("one"));
        assert!(k.waiting());
        assert_eq!(k.press(["C"]), None);
        assert_eq!(k.press(["D"]).as_deref(), Some("three"));
        assert!(!k.waiting());
        assert!(Keybinds::parse(r#"{"bad":[["A"],["B"],["C"]]}"#).is_err());
    }

    #[test]
    fn event_chords_support_multiple_held_keys_and_ignore_unrelated_keys() {
        let k = Keybinds::parse(r#"{"one":[["B"]],"chord":[["A","B"]],"modified":[["CTRL","B"]]}"#)
            .unwrap();
        let down = |keys: &[&str]| keys.iter().map(|k| k.to_string()).collect::<BTreeSet<_>>();
        assert_eq!(k.event_chord("B", &down(&["A", "B"])), chord(["A", "B"]));
        assert_eq!(k.event_chord("B", &down(&["B", "C"])), chord(["B"]));
        assert_eq!(
            k.event_chord("B", &down(&["CTRL", "B", "A"])),
            chord(["CTRL", "B"])
        );
    }
}
