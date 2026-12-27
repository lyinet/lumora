#[path = "../src/recorder/video_retry.rs"]
mod video_retry;

use video_retry::{VideoRetry, VIDEO_RETRY_DELAY};

#[test]
fn one_retry_fits_inside_a_60_fps_interval() {
    assert!(!VIDEO_RETRY_DELAY.is_zero());
    assert!(VIDEO_RETRY_DELAY < std::time::Duration::from_secs(1) / 60);
}

#[test]
fn writable_frames_never_retain() {
    let mut queue = VideoRetry::<u32>::new();
    assert!(!queue.on_frame(false, || panic!("unexpected retain")));
    assert_eq!(queue.take(), None);
}

#[test]
fn busy_burst_coalesces_and_releases_the_old_surface() {
    use std::rc::Rc;
    let mut queue = VideoRetry::new();
    let first = Rc::new(1);
    assert!(queue.on_frame(true, || first.clone()));
    assert_eq!(Rc::strong_count(&first), 2);
    for n in 2..=4096 {
        assert!(!queue.on_frame(true, || Rc::new(n)));
    }
    assert_eq!(Rc::strong_count(&first), 1);
    assert_eq!(queue.take().as_deref(), Some(&4096));
    assert!(queue.take().is_none());
}

#[test]
fn success_cancels_stale_retry_and_next_busy_frame_reuses_timer() {
    let mut queue = VideoRetry::new();
    assert!(queue.on_frame(true, || 1));
    assert!(!queue.on_frame(false, || 2));
    assert_eq!(queue.take(), None);
    assert!(queue.on_frame(true, || 3));
    assert!(!queue.on_frame(false, || 4));
    assert!(!queue.on_frame(true, || 5));
    assert_eq!(queue.take(), Some(5));
}

#[test]
fn busy_retry_or_teardown_consumes_slot_once() {
    let mut queue = VideoRetry::new();
    for i in 0..256 {
        assert!(queue.on_frame(true, || i));
        assert_eq!(queue.take(), Some(i));
        assert_eq!(queue.take(), None);
    }
}
