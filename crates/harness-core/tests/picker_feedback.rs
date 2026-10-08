//! On-device feedback: score adjustment math, speed averages, persistence.
use harness_core::TaskKind;
use harness_core::feedback::{FeedbackStore, Signal, SpeedTable, Tally};

fn store() -> (tempfile::TempDir, FeedbackStore) {
    let dir = tempfile::tempdir().unwrap();
    let s = FeedbackStore::load(&dir.path().join("feedback.json"));
    (dir, s)
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

fn record_n(s: &mut FeedbackStore, model: &str, task: TaskKind, signal: Signal, n: usize) {
    for _ in 0..n {
        s.record(model, task, signal);
    }
}

#[test]
fn no_feedback_is_exactly_neutral() {
    let (_d, s) = store();
    assert_eq!(s.adjustment("qwen3.5-9b", TaskKind::Chat), 1.0);
    assert_eq!(s.tally("qwen3.5-9b", TaskKind::Chat), Tally::default());
}

#[test]
fn one_vote_moves_a_little() {
    let (_d, mut s) = store();
    s.record("m", TaskKind::Chat, Signal::ThumbsUp);
    // mean = (1 + 4) / (1 + 8) = 0.5556 -> 1 + 0.0556 * 1.2
    assert!(approx(s.adjustment("m", TaskKind::Chat), 1.0 + (5.0 / 9.0 - 0.5) * 1.2));
    s.record("n", TaskKind::Chat, Signal::ThumbsDown);
    // mean = 4 / 9
    assert!(approx(s.adjustment("n", TaskKind::Chat), 1.0 + (4.0 / 9.0 - 0.5) * 1.2));
}

#[test]
fn three_downs_follow_the_formula() {
    let (_d, mut s) = store();
    record_n(&mut s, "m", TaskKind::Code, Signal::ThumbsDown, 3);
    // mean = 4 / 11
    assert!(approx(s.adjustment("m", TaskKind::Code), 1.0 + (4.0 / 11.0 - 0.5) * 1.2));
}

#[test]
fn many_votes_hit_the_bounds() {
    let (_d, mut s) = store();
    record_n(&mut s, "good", TaskKind::Chat, Signal::ThumbsUp, 200);
    record_n(&mut s, "bad", TaskKind::Chat, Signal::ThumbsDown, 200);
    assert!(approx(s.adjustment("good", TaskKind::Chat), 1.3));
    assert!(approx(s.adjustment("bad", TaskKind::Chat), 0.7));
}

#[test]
fn more_votes_move_further() {
    let (_d, mut s) = store();
    let mut last = 1.0;
    for _ in 0..6 {
        s.record("m", TaskKind::Chat, Signal::ThumbsDown);
        let now = s.adjustment("m", TaskKind::Chat);
        assert!(now < last, "{now} !< {last}");
        last = now;
    }
}

#[test]
fn a_retry_counts_half_a_thumbs_down() {
    let (_d, mut s) = store();
    record_n(&mut s, "a", TaskKind::Chat, Signal::Retry, 2);
    s.record("b", TaskKind::Chat, Signal::ThumbsDown);
    assert!(approx(s.adjustment("a", TaskKind::Chat), s.adjustment("b", TaskKind::Chat)));
    assert_eq!(s.tally("a", TaskKind::Chat), Tally { ups: 0, downs: 0, retries: 2 });
}

#[test]
fn ups_and_downs_balance_out() {
    let (_d, mut s) = store();
    record_n(&mut s, "m", TaskKind::Chat, Signal::ThumbsUp, 5);
    record_n(&mut s, "m", TaskKind::Chat, Signal::ThumbsDown, 5);
    assert!(approx(s.adjustment("m", TaskKind::Chat), 1.0));
}

#[test]
fn tallies_are_per_task() {
    let (_d, mut s) = store();
    s.record("m", TaskKind::Code, Signal::ThumbsUp);
    assert_eq!(s.tally("m", TaskKind::Code).ups, 1);
    assert_eq!(s.tally("m", TaskKind::Chat), Tally::default());
    assert_eq!(s.adjustment("m", TaskKind::Chat), 1.0);
    assert!(s.data.tallies.contains_key("m/code"));
}

#[test]
fn speeds_keep_a_running_average() {
    let mut t = SpeedTable::default();
    assert!(t.get("m", "Q4_K_M").is_none());
    t.record("m", "Q4_K_M", 100.0, 20.0);
    t.record("m", "Q4_K_M", 200.0, 40.0);
    t.record("m", "Q4_K_M", 300.0, 60.0);
    let s = t.get("m", "Q4_K_M").unwrap();
    assert_eq!(s.samples, 3);
    assert!(approx(s.prompt_tps, 200.0) && approx(s.decode_tps, 40.0));
    assert!(t.get("m", "Q8_0").is_none());
    assert!(t.models.contains_key("m/Q4_K_M"));
    t.record("m", "Q4_K_M", f32::NAN, 10.0);
    assert_eq!(t.get("m", "Q4_K_M").unwrap().samples, 3);
}

/// A run that decoded nothing (cancelled at once, or an engine reporting 0
/// tok/s) measures no speed: it must not drag the average down, or the picker
/// would think the model got slower.
#[test]
fn a_sample_with_no_decoded_tokens_is_ignored() {
    let mut t = SpeedTable::default();
    t.record("m", "Q4_K_M", 100.0, 40.0);
    t.record("m", "Q4_K_M", 100.0, 0.0);
    let s = t.get("m", "Q4_K_M").unwrap();
    assert_eq!((s.samples, s.decode_tps), (1, 40.0));
    t.record("n", "Q4_K_M", 100.0, 0.0);
    assert!(t.get("n", "Q4_K_M").is_none());
    // A cached prompt (0 tok/s of prompt work) still counts.
    t.record("m", "Q4_K_M", 0.0, 20.0);
    assert_eq!(t.get("m", "Q4_K_M").unwrap().samples, 2);
}

#[test]
fn save_and_load_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested").join("feedback.json");
    let mut s = FeedbackStore::load(&path);
    s.record("qwen3.5-9b", TaskKind::Code, Signal::ThumbsUp);
    s.record("qwen3.5-9b", TaskKind::Code, Signal::Retry);
    s.data.speeds.record("qwen3.5-9b", "Q4_K_M", 300.0, 19.5);
    s.save().unwrap();
    assert_eq!(s.path(), path.as_path());

    let back = FeedbackStore::load(&path);
    assert_eq!(back.data, s.data);
    assert_eq!(back.tally("qwen3.5-9b", TaskKind::Code), Tally { ups: 1, downs: 0, retries: 1 });
    // Atomic write leaves no temp file behind.
    let names: Vec<String> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["feedback.json".to_string()]);
}

#[test]
fn saving_twice_replaces_the_file() {
    let (dir, mut s) = store();
    s.record("m", TaskKind::Chat, Signal::ThumbsDown);
    s.save().unwrap();
    s.record("m", TaskKind::Chat, Signal::ThumbsDown);
    s.save().unwrap();
    let back = FeedbackStore::load(&dir.path().join("feedback.json"));
    assert_eq!(back.tally("m", TaskKind::Chat).downs, 2);
}

#[test]
fn missing_file_starts_empty() {
    let dir = tempfile::tempdir().unwrap();
    let s = FeedbackStore::load(&dir.path().join("nope.json"));
    assert!(s.data.tallies.is_empty() && s.data.speeds.models.is_empty());
}

#[test]
fn corrupt_file_is_moved_aside_and_store_starts_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("feedback.json");
    std::fs::write(&path, b"{ this is not json").unwrap();
    let mut s = FeedbackStore::load(&path);
    assert!(s.data.tallies.is_empty());
    assert!(!path.exists());
    let aside = dir.path().join("feedback.json.corrupt");
    assert_eq!(std::fs::read(&aside).unwrap(), b"{ this is not json");
    // The fresh store saves normally afterwards.
    s.record("m", TaskKind::Chat, Signal::ThumbsUp);
    s.save().unwrap();
    assert_eq!(FeedbackStore::load(&path).tally("m", TaskKind::Chat).ups, 1);
}

#[test]
fn file_with_only_speeds_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("feedback.json");
    std::fs::write(&path, br#"{"speeds":{"models":{"m/Q4_K_M":{"prompt_tps":1.0,"decode_tps":2.0,"samples":1}}}}"#).unwrap();
    let s = FeedbackStore::load(&path);
    assert!(path.exists());
    assert_eq!(s.data.speeds.get("m", "Q4_K_M").unwrap().decode_tps, 2.0);
}
