//! A comment may mention Button::new("x") without drawing one.
fn controls() {
    let a = Input::new(&state);
    let b = Button::new("go").primary();
    let c = Select::new(&state);
    let d = row.input_h(size);
    let e = button.large();
    let f = button.small();
    let g = button.xsmall();
    let ok = InputState::new(window, cx);
    let fine = text_input(&state, ControlSize::Default);
}
