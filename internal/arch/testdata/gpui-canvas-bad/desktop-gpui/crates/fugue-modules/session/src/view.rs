//! What rule "no notify while a canvas is drawn" flags and allows.

fn flagged(this: WeakEntity<View>) {
    canvas(
        |_, _, cx| {
            cx.notify(ID);
        },
        move |_, _, _, cx| {
            this.update(cx, |_, cx| {
                cx.notify();
            })
        },
    );
}

fn named(this: WeakEntity<View>) {
    let ask = move |_, _, cx: &mut App| {
        this.update(cx, |_, cx| cx.notify()).ok();
    };
    canvas(ask, |_, _, _, _| {});
}

fn allowed(this: WeakEntity<View>) {
    // cx.notify() in a comment, "cx.notify()" in a string.
    canvas(
        |_, window, cx| {
            window.defer(cx, move |_, cx| cx.notify(ID));
            window.on_next_frame(move |_, cx| cx.notify(ID));
        },
        move |_, _, window, _| {
            window.on_mouse_event(move |_: &MouseDownEvent, _, _, cx| {
                cx.notify(ID);
            });
        },
    );
    button().on_click(move |_, _, cx| cx.notify(ID));
}

fn literal() {
    canvas(
        |_, _, cx| {
            let end = ')';
            let quote = '\'';
            cx.notify(ID);
        },
        |_, _, _, _| {},
    );
}

fn deferred_by_name() {
    let window = cx.notify(ID);
    canvas(
        |_, window, cx| {
            let later = move |cx: &mut App| cx.notify(ID);
            cx.defer(later);
        },
        |_, _, _, _| {},
    );
}

fn both_named() {
    let layout = |_, _, _| {};
    let paint = move |_, _, _, cx| cx.notify(ID);
    canvas(layout, paint);
}
