use super::*;

fn ask(value: Value) -> Value { serde_json::from_str(&answer(value.to_string().as_bytes())).unwrap() }

#[test]
fn reservations_and_late_callbacks_do_not_reach_a_later_call() {
    let mut slot = Slot::new();
    let first = slot.reserve().unwrap();
    assert_eq!(slot.reserve(), Err("busy"));
    slot.publish(first, "first");
    let callback = slot.get(first).unwrap();
    assert_eq!(slot.reserve(), Err("busy"));
    assert!(slot.take(0).is_none() && slot.take(first + 1).is_none());
    assert_eq!(*slot.take(first).unwrap(), "first");
    let second = slot.reserve().unwrap();
    assert_ne!(first, second);
    slot.publish(second, "second");
    assert!(slot.get(first).is_none() && slot.take(first).is_none());
    assert_eq!((*callback, *slot.get(second).unwrap()), ("first", "second"));
    assert_eq!(*slot.take(second).unwrap(), "second");
}

#[test]
fn handles_never_wrap_or_reuse() {
    let mut slot: Slot<()> = Slot::new();
    slot.next = u64::MAX;
    assert_eq!(slot.reserve(), Err("handles_exhausted"));
    assert!(slot.opening.is_none() && slot.active.is_none());
}

#[test]
fn failed_or_panicking_setup_releases_its_reservation() {
    assert_eq!(begin(false, false, || None), Err("unsupported"));
    assert!(slot().opening.is_none());
    let result = catch_unwind(|| begin(false, false, || panic!("synthetic setup failure")));
    assert!(result.is_err() && slot().opening.is_none());
    assert_eq!(begin(false, false, || None), Err("unsupported"));
}

#[test]
fn outgoing_setup_requires_explicit_consent_before_any_io() {
    let open = json!({"op":"open","inbox":"/synthetic/inbox","account":"1","peer":"2","key":"00","cookies":"synthetic","calls":false});
    assert_eq!(ask(open.clone())["error"], "consent_required");
    let mut open = open;
    open["consent"] = true.into();
    assert_eq!(ask(open)["error"], "wrong_account");
    assert_eq!(ask(json!({"op":"enter","account":"1","cookies":"synthetic","group":"2"}))["error"], "consent_required");
    assert_eq!(ask(json!({"op":"enter","account":"1","cookies":"synthetic","group":"2","video":true,"consent":true}))["error"], "unsupported_group_video");
}

#[test]
fn account_and_identifiers_are_checked_before_setup() {
    assert!(account_matches("1", "c_user=1; xs=synthetic; datr=synthetic"));
    assert!(!account_matches("2", "c_user=1; xs=synthetic; datr=synthetic"));
    for id in ["", "0", "-1", "one", "1/2", "18446744073709551616"] { assert!(!identifier(id)); }
    assert!(identifier("42"));
    assert_eq!(ask(json!({"op":"open","inbox":"relative","account":"1","peer":"2","key":"00","cookies":"synthetic","calls":null}))["error"], "input_invalid");
}

#[test]
fn malformed_requests_and_stale_controls_fail_closed() {
    for value in [json!({}), json!({"op":"mute","handle":1,"on":true,"extra":1}), json!({"op":"news","handle":-1}), json!({"op":"answer","handle":"1"})] {
        assert_eq!(ask(value)["error"], "question");
    }
    for op in ["news", "people", "answer", "moved"] { assert_eq!(ask(json!({"op":op,"handle":u64::MAX}))["error"], "no_call"); }
    assert_eq!(ask(json!({"op":"leave","handle":u64::MAX}))["ok"], true);
}

#[test]
fn c_buffers_are_bounded_silent_and_wiped_for_stale_handles() {
    unsafe {
        assert!(pigeon_call_ask(std::ptr::null(), 1).is_null());
        assert!(pigeon_call_ask(b"x".as_ptr(), super::super::MAX_QUESTION + 1).is_null());
        let mut samples = [123_i16; 8];
        pigeon_call_play(u64::MAX, samples.as_mut_ptr(), samples.len());
        assert_eq!(samples, [0; 8]);
        samples.fill(321);
        pigeon_call_said(u64::MAX, samples.as_mut_ptr(), samples.len());
        assert_eq!(samples, [0; 8]);
        pigeon_call_play(0, std::ptr::null_mut(), 8);
        pigeon_call_said(0, std::ptr::null_mut(), 8);
        // Rejected lengths are never dereferenced, even with a one-element buffer.
        samples.fill(99);
        pigeon_call_play(0, samples.as_mut_ptr(), SAMPLES + 1);
        assert_eq!(samples, [99; 8]);
        pigeon_call_show(0, b"x".as_ptr(), PICTURE + 1, 0);
        assert_eq!(pigeon_call_seen(0, std::ptr::null_mut(), PICTURE + HEADER, 0), 0);
        assert_eq!(pigeon_call_seen(0, samples.as_mut_ptr().cast(), HEADER - 1, 0), 0);
    }
    assert_eq!(pigeon_call_rate(0), 0);
    assert!(!pigeon_call_wants_refresh(0));
    pigeon_call_refresh(0);
    pigeon_call_end(0);
}

fn seen() -> Seen {
    Seen { at: 0x1234_5678_90ab_cdef, track: Arc::default(), fresh: true, whole: false, picture: Arc::from([0, 0, 0, 1, 0x65]) }
}

#[test]
fn video_frames_preserve_timestamp_flags_and_annex_b() {
    let seen = seen();
    let mut out = [0xff; 40];
    assert_eq!(frame(&seen, &mut out), HEADER + 5);
    assert_eq!(u64::from_le_bytes(out[..8].try_into().unwrap()), seen.at);
    assert_eq!(&out[8..HEADER], &[1, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(&out[HEADER..HEADER + 5], &*seen.picture);
    assert!(out[HEADER + 5..].iter().all(|byte| *byte == 0xff));
    let mut seen = seen;
    seen.fresh = false; seen.whole = true;
    frame(&seen, &mut out);
    assert_eq!(out[8], 2);
}

#[test]
fn video_frames_are_never_partially_copied_or_mixed_between_tracks() {
    let mut out = [0xa5; HEADER + 4];
    let mut seen = seen();
    assert_eq!(frame(&seen, &mut out), HEADER + 5);
    assert!(out.iter().all(|byte| *byte == 0xa5));
    seen.track = Arc::from("group-camera");
    assert_eq!(frame(&seen, &mut out), 0);
    assert!(out.iter().all(|byte| *byte == 0xa5));
    seen.track = Arc::default();
    seen.picture = vec![0; PICTURE + 1].into();
    assert_eq!(frame(&seen, &mut out), HEADER + PICTURE + 1);
    assert!(out.iter().all(|byte| *byte == 0xa5));
}

#[test]
fn group_people_and_every_terminal_event_have_a_ui_representation() {
    let all = people(vec![Person { id:"31".into(), ringing: true, muted: true, shows:vec!["camera".into()] }]);
    assert_eq!(all, json!([{"id":"31","ringing":true,"muted":true}]));
    for (end, code) in [(End::Ended,10),(End::Left,10),(End::Elsewhere,11),(End::Lost,12),(End::Unproven,13),(End::Failed,14),(End::Unanswered,15)] {
        assert_eq!(number(News::Over(end)), code);
    }
    assert_eq!(number(News::Rings { video:true }), 2);
    assert_eq!(number(News::People), 9);
}
