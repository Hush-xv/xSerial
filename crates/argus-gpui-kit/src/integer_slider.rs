//! Link an integer slider to an editable field. Keep the full value in the
//! field even when the visible slider range is temporarily smaller.
use gpui_kit::{
    component::{
        input::{InputEvent, InputState},
        slider::{SliderEvent, SliderState},
    },
    *,
};

pub fn slider<V: 'static>(
    limit: u16,
    window: &mut Window,
    cx: &mut Context<V>,
    change: impl Fn(&mut V, u16, &mut Window, &mut Context<V>) + 'static,
) -> (Entity<SliderState>, Subscription) {
    let slider = cx.new(|_| SliderState::new().min(0.).max(f32::from(limit)).step(1.));
    let sub = cx.subscribe_in(
        &slider,
        window,
        move |this, _, event: &SliderEvent, window, cx| {
            let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
            let offset = value.end().round().clamp(0., f32::from(u16::MAX)) as u16;
            change(this, offset, window, cx);
        },
    );
    (slider, sub)
}

pub fn field<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    commit: impl Fn(&mut V, &str, &mut Window, &mut Context<V>) -> Result<(), u16> + 'static,
) -> (Entity<InputState>, Subscription) {
    let input = cx.new(|cx| InputState::new(window, cx));
    let sub = cx.subscribe_in(&input, window, move |this, input, event, window, cx| {
        if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
            let text = input.read(cx).value().to_string();
            if let Err(previous) = commit(this, &text, window, cx) {
                input.update(cx, |state, cx| {
                    state.set_value(previous.to_string(), window, cx)
                });
            }
            cx.notify();
        }
    });
    (input, sub)
}

pub fn sync(
    slider: &Entity<SliderState>,
    input: &Entity<InputState>,
    value: u16,
    limit: u16,
    window: &mut Window,
    cx: &mut App,
) {
    slider.update(cx, |state, cx| {
        if state.max_value() != f32::from(limit) {
            let held = std::mem::replace(state, SliderState::new());
            *state = held.max(f32::from(limit));
            cx.notify();
        }
        let shown = f32::from(value.min(limit));
        if (state.value().end() - shown).abs() >= 0.5 {
            state.set_value(shown, window, cx);
        }
    });
    let typing = input.read(cx).focus_handle(cx).is_focused(window);
    if !typing && input.read(cx).value() != value.to_string() {
        input.update(cx, |state, cx| {
            state.set_value(value.to_string(), window, cx)
        });
    }
}
