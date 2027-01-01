//! Link an integer slider to an editable field. Keep the full value in the
//! field even when the visible slider range is temporarily smaller.
use gpui_kit::{
    component::{
        input::{InputEvent, InputState},
        slider::{SliderEvent, SliderState},
    },
    *,
};

fn slider_value_to_u16(value: f32) -> u16 {
    if value.is_finite() {
        value.round().clamp(0., f32::from(u16::MAX)) as u16
    } else {
        0
    }
}

fn format_u16_stack(mut value: u16, buf: &mut [u8; 5]) -> &str {
    let mut pos = buf.len();
    loop {
        pos -= 1;
        buf[pos] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[pos..]).unwrap_or("0")
}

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
            change(this, slider_value_to_u16(value.end()), window, cx);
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
    if !typing {
        let mut buf = [0u8; 5];
        let expected = format_u16_stack(value, &mut buf);
        if input.read(cx).value().as_str() != expected {
            let text = expected.to_owned();
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{format_u16_stack, slider_value_to_u16};

    #[test]
    fn format_u16_stack_matches_decimal_without_allocating() {
        let mut buf = [0u8; 5];
        for value in [0u16, 1, 9, 10, 42, 999, 1000, u16::MAX] {
            assert_eq!(format_u16_stack(value, &mut buf), value.to_string());
        }
        assert_ne!(format_u16_stack(5, &mut buf), "05");
    }

    #[test]
    fn slider_value_to_u16_rounds_clamps_and_guards_non_finite() {
        assert_eq!(slider_value_to_u16(-12.3), 0);
        assert_eq!(slider_value_to_u16(0.0), 0);
        assert_eq!(slider_value_to_u16(12.4), 12);
        assert_eq!(slider_value_to_u16(12.6), 13);
        assert_eq!(slider_value_to_u16(70_000.0), u16::MAX);
        assert_eq!(slider_value_to_u16(f32::NAN), 0);
        assert_eq!(slider_value_to_u16(f32::INFINITY), 0);
    }
}
