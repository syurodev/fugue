use super::*;

fn key(n: u64) -> DiagramKey {
    DiagramKey { source: (n, 1), look: 0, width: 600, height: 1200, scale: 200, zoom: false }
}

type Test = Drawings<u64, ()>;

fn done(d: &mut Test, n: u64, bytes: usize) -> Vec<u64> {
    d.finished(d.generation(), key(n), Ok((n, bytes)))
}

#[test]
fn two_run_at_once_what_is_seen_first_and_a_block_waits_for_one_picture_only() {
    let mut d = Test::default();
    for owner in 1..=4 {
        assert_eq!(d.want(owner, key(owner), owner == 4, || ()), Drawing::Pending);
    }
    assert_eq!(d.start().map(|s| s.0), Some(key(4)));
    assert_eq!(d.start().map(|s| s.0), Some(key(1)));
    assert_eq!(d.start(), None);
    // The second block wants another one now: the first wish is gone.
    d.want(2, key(5), false, || ());
    done(&mut d, 4, 4);
    assert_eq!(d.start().map(|s| s.0), Some(key(3)));
    done(&mut d, 1, 4);
    assert_eq!(d.start().map(|s| s.0), Some(key(5)));
    assert_eq!(d.want(9, key(1), false, || ()), Drawing::Ready(1));
}

#[test]
fn a_released_block_is_not_drawn_and_the_same_picture_is_drawn_once() {
    let mut d = Test::default();
    d.want(1, key(1), true, || ());
    d.release(1);
    assert_eq!(d.start(), None);
    d.want(1, key(2), true, || ());
    d.want(2, key(2), true, || ());
    assert!(d.start().is_some());
    assert_eq!(d.start(), None);
    d.want(3, key(2), true, || panic!("it runs already"));
}

/// The blocks on screen ask in turn, as frames do: nothing is drawn again and again.
#[test]
fn pictures_on_screen_over_the_kept_bound_stay_and_the_drawing_settles() {
    for bytes in [KEPT_BYTES / 2 + 1, HELD_BYTES / 2 + 1] {
        let mut d = Test::default();
        let mut started = 0;
        for _ in 0..10 {
            for owner in 1..=2 {
                d.want(owner, key(owner), true, || ());
            }
            while let Some((drawn, ())) = d.start() {
                started += 1;
                done(&mut d, drawn.source.0, bytes);
            }
        }
        assert_eq!(started, 2, "{bytes}");
        assert_eq!(d.want(1, key(1), true, || ()), Drawing::Ready(1));
        let second = d.want(2, key(2), true, || ());
        assert_eq!(second == Drawing::NoRoom, bytes * 2 > HELD_BYTES, "{second:?}");
    }
}

#[test]
fn what_nobody_shows_is_bounded_and_letting_go_makes_room() {
    let mut d = Test::default();
    let half = HELD_BYTES / 2 + 1;
    done(&mut d, 1, half);
    d.want(1, key(1), true, || ());
    done(&mut d, 2, half);
    assert_eq!(d.want(2, key(2), true, || ()), Drawing::NoRoom);
    let freed = d.freed();
    assert_eq!(d.release(1), [1]);
    assert_eq!(d.freed(), freed + 1);
    assert_eq!(d.want(2, key(2), true, || ()), Drawing::Ready(2));
}

#[test]
fn a_block_told_there_is_no_picture_or_shown_a_smaller_one_frees_room() {
    let mut d = Test::default();
    let half = HELD_BYTES / 2 + 1;
    // A drawing that fails, known before the others are there.
    d.want(9, key(3), true, || ());
    d.start();
    d.finished(0, key(3), Err(("no".into(), false)));
    done(&mut d, 1, half);
    d.want(1, key(1), true, || ());
    done(&mut d, 2, half);
    assert_eq!(d.want(2, key(2), true, || ()), Drawing::NoRoom);
    // The first one is told there is none for what it asks now: what it showed is no longer its own.
    let freed = d.freed();
    assert_eq!(d.want(1, key(3), true, || ()), Drawing::Failed("no".into()));
    assert_eq!(d.freed(), freed + 1);
    assert_eq!(d.want(2, key(2), true, || ()), Drawing::Ready(2));
    // A smaller picture in place of a larger one frees room too.
    done(&mut d, 4, 10);
    assert_eq!(d.want(2, key(4), true, || ()), Drawing::Ready(4));
    assert_eq!(d.freed(), freed + 2);
}

#[test]
fn a_failure_is_kept_for_every_size_only_when_size_has_nothing_to_do_with_it() {
    let mut d = Test::default();
    for (n, every) in [(1, true), (2, false)] {
        d.want(1, key(n), true, || ());
        d.start();
        d.finished(0, key(n), Err(("no".into(), every)));
        assert_eq!(d.want(1, key(n), true, || ()), Drawing::Failed("no".into()));
        let wider = d.want(1, DiagramKey { width: 900, ..key(n) }, true, || ());
        assert_eq!(wider == Drawing::Pending, !every);
        assert_eq!(d.want(1, DiagramKey { look: 7, ..key(n) }, true, || ()), Drawing::Pending);
    }
}

#[test]
fn the_zoom_views_picture_goes_with_it() {
    let mut d = Test::default();
    let zoom = DiagramKey { zoom: true, ..key(1) };
    d.want(1, zoom, true, || ());
    d.start();
    assert!(d.finished(0, zoom, Ok((7, HELD_BYTES))).is_empty());
    assert_eq!(d.want(1, zoom, true, || ()), Drawing::Ready(7));
    assert_eq!(d.release(1), [7]);
}

#[test]
fn a_zoom_picture_that_comes_after_its_view_closed_is_not_kept() {
    let mut d = Test::default();
    let zoom = DiagramKey { zoom: true, ..key(1) };
    d.want(1, zoom, true, || ());
    d.start();
    assert_eq!(d.release(1), Vec::<u64>::new());
    assert_eq!(d.finished(0, zoom, Ok((1, 10))), [1]);
    assert_eq!(d.want(2, zoom, true, || ()), Drawing::Pending);
}

#[test]
fn a_lock_leaves_nothing_and_drops_what_was_being_drawn() {
    let mut d = Test::default();
    done(&mut d, 1, 4);
    d.want(1, key(1), true, || ());
    d.want(2, key(2), true, || ());
    d.want(3, key(3), true, || ());
    d.want(4, key(4), true, || ());
    d.finished(0, key(9), Err(("no".into(), true)));
    d.start();
    d.start();
    assert_eq!(d.lock(), [1]);
    assert_eq!(d.want(1, key(1), true, || ()), Drawing::Pending);
    assert_eq!(d.want(9, key(9), true, || ()), Drawing::Pending);
    // The two from before the lock still count as running, and what they make is not kept.
    assert_eq!(d.start(), None);
    assert_eq!(d.finished(0, key(2), Ok((2, 4))), [2]);
    assert_eq!(d.want(2, key(2), true, || ()), Drawing::Pending);
}
