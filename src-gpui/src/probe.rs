//! Dispatch exclusively inside this GPUI window. No global input or clipboard.
use super::*;

/// Three frames per layout: change width, let GPUI measure, check the raw anchor.
pub(super) fn reflow(view: Entity<Lab>, w: &mut Window, frame: usize) {
    w.on_next_frame(move |w, cx| {
        view.update(cx, |v, cx| {
            let len = v.doc.byte_len();
            let mixed=v.doc.lines()>=200;
            let row=if mixed{(v.doc.lines()/200)*100-1}else{0};
            let anchor = if mixed {v.doc.start(row)+8}else{len/2};
            match frame {
                6 => {
                    v.selection.start(anchor - 3, false);
                    v.selection.end = anchor + 7;
                    v.selection.dragging = false;
                    v.seek(anchor, cx);
                }
                12..=191 if v.mode == Mode::Flow && frame.is_multiple_of(3) => {
                    v.width_override = Some([900., 450., 900.][(frame / 3 - 4) % 3]);
                    cx.notify();
                }
                12..=191 if v.mode == Mode::Flow && frame % 3 == 2 => {
                    let top = v.flow_top();
                    let width = v.width_override.unwrap();
                    let actual=f32::from(v.flow.viewport_bounds().size.width);
                    let height=v.flow.bounds_for_item(v.flow.logical_scroll_top().item_ix)
                        .map_or(0.,|b|f32::from(b.size.height));
                    let ok = (actual-width).abs()<1. && height>=20.
                        && (!mixed || height>=((4000.*v.advance/width).floor()*20.))
                        && top <= anchor
                        && (anchor - top) as f32 * v.advance <= width
                        && v.selection.range() == (anchor - 3..anchor + 7);
                    println!("width={width} actual={actual} height={height} top={top} anchor={anchor} ok={ok}");
                }
                195 if mixed=>v.jump(row+1,cx),
                195 => {
                    let tail = v
                        .doc
                        .find_literal(0, "TAIL", &Default::default())
                        .expect("marker");
                    assert_eq!(tail, len - 4);
                    v.seek(tail, cx);
                }
                205 => {
                    let h = &v.uniform.0.borrow().base_handle;
                    println!(
                        "end mode={:?} len={len} flow_top={} x={} limit={} advance={}",
                        v.mode,
                        if v.mode == Mode::Flow {
                            v.flow_top()
                        } else {
                            0
                        },
                        f32::from(h.offset().x),
                        f32::from(h.max_offset().x),
                        v.advance
                    );
                }
                _ => {}
            }
        });
        if frame >= 210 {
            cx.quit()
        } else {
            reflow(view, w, frame + 1)
        }
    });
}

pub(super) fn horizontal(view: Entity<Lab>, window: &mut Window, frame: usize) {
    window.on_next_frame(move |w, cx| {
        match frame {
            8 => view.update(cx, |v, cx| v.jump(99, cx)),
            16 | 36 => view.update(cx, |v, cx| {
                let handle = &v.uniform.0.borrow().base_handle;
                let x = if frame == 16 { -100000. } else { 0. };
                handle.set_offset(point(px(x), handle.offset().y));
                cx.notify();
            }),
            25 | 45 => {
                let v = view.read(cx);
                let handle = &v.uniform.0.borrow().base_handle;
                println!(
                    "frame={frame} row={:?} x={} limit={} bytes={}",
                    first_row(v, cx),
                    f32::from(handle.offset().x),
                    f32::from(handle.max_offset().x),
                    v.doc.row(99).len()
                );
                if frame == 45 {
                    cx.quit();
                    return;
                }
            }
            _ => {}
        }
        horizontal(view, w, frame + 1);
    });
}

pub(super) fn trace_gestures(window: &mut Window) {
    window.on_mouse_event(|e: &MouseMoveEvent, phase, _, _| {
        if phase.capture() {
            println!(
                "gesture move left={}",
                e.pressed_button == Some(MouseButton::Left)
            );
        }
    });
    window.on_mouse_event(|_: &MouseExitEvent, phase, _, _| {
        if phase.capture() {
            println!("gesture exit");
        }
    });
    window.on_mouse_event(|_: &MouseUpEvent, phase, _, _| {
        if phase.capture() {
            println!("gesture release");
        }
    });
}

/// Close only the synthetic secondary window, after it has drawn.
fn close_child(w: &mut Window, left: u8) {
    w.on_next_frame(move |w, cx| {
        if left == 0 {
            println!("closing child windows={}", cx.windows().len());
            w.remove_window();
        } else {
            close_child(w, left - 1)
        }
    });
}

pub(super) fn windows(w: &mut Window, count: u8, frame: usize) {
    w.on_next_frame(move |w, cx| {
        if frame > 1200 {
            eprintln!("child window did not close in time");
            cx.quit();
        } else if cx.windows().len() == 1 && frame.is_multiple_of(12) {
            if count == 20 {
                println!("cycles={count} remaining={}", cx.windows().len());
                cx.quit();
                return;
            }
            gpui_kit::open_window(
                WindowOptions {
                    focus: false,
                    ..Default::default()
                },
                cx,
                |child, cx| {
                    close_child(child, 3);
                    cx.new(|cx| Lab::new(Mode::B, Arc::new(corpus(1000, false)), child, cx))
                },
            )
            .detach_and_log_err(cx);
            windows(w, count + 1, frame + 1);
        } else {
            windows(w, count, frame + 1)
        }
    });
}

#[derive(Default)]
pub(super) struct Jumps {
    seed: u64,
    pending: Option<(usize, Instant)>,
    intervals: Vec<f64>,
    errors: usize,
}
impl Jumps {
    pub(super) fn schedule(mut self, view: Entity<Lab>, window: &mut Window, frame: usize) {
        window.on_next_frame(move |w,cx| {
            if frame>=8 && frame.is_multiple_of(2) {
                let lab=view.read(cx);
                if let Some((expected,at))=self.pending.take() {
                    let actual=first_row(lab,cx);
                    let id=format!("{expected:08}");
                    if actual!=Some(expected) || !lab.doc.row(expected).starts_with(id.as_bytes()) {
                        self.errors+=1;
                        if self.errors<=5 {println!("jump expected={expected} actual={actual:?}");}
                    }
                    self.intervals.push(at.elapsed().as_secs_f64()*1000.);
                }
                if self.intervals.len()==1000 {
                    println!("model_jumps=1000 mode={:?} errors={} callback_2frames_p95_ms={:.3} max_ms={:.3}", lab.mode, self.errors, quantile(&mut self.intervals,0.95),quantile(&mut self.intervals,1.));
                    cx.quit();return;
                }
                self.seed=self.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                // Exclude the last viewport where top alignment would be clamped.
                let target=((self.seed>>16) as usize)%lab.doc.lines().saturating_sub(64).max(1);
                self.pending=Some((target,Instant::now()));
                view.update(cx, |v,cx|v.jump(target,cx));
            }
            self.schedule(view,w,frame+1);
        });
    }
}

/// Fixed S1 selection while the document grows. No per-frame jump after setup.
pub(super) struct Hold {
    row: usize,
    started: bool,
    checks: usize,
    mismatches: usize,
}
impl Hold {
    pub(super) fn new(lines: usize) -> Self {
        Self {
            row: lines / 2,
            started: false,
            checks: 0,
            mismatches: 0,
        }
    }
    pub(super) fn observe(
        &mut self,
        lab: &mut Lab,
        cx: &mut Context<Lab>,
        top: Option<usize>,
        elapsed: f64,
        warm: f64,
        seconds: f64,
    ) {
        let start = self.row * 80 + 3;
        let range = start..start + 251;
        if !self.started && elapsed > 0.5 {
            if let Some(ed) = &lab.editor {
                ed.update(cx, |s, cx| s.set_selected_range(range.clone(), cx));
            } else {
                lab.selection.start(start, false);
                lab.selection.end = range.end;
                lab.selection.dragging = false;
            }
            lab.jump(self.row, cx);
            self.started = true;
            return;
        }
        if elapsed < warm + self.checks as f64 + 1.0 {
            return;
        }
        let (actual, exact) = if let Some(ed) = &lab.editor {
            let s = ed.read(cx);
            (
                s.selected_range(),
                s.selected_text().to_string().as_bytes() == lab.doc.slice(range.clone()).as_ref(),
            )
        } else {
            let actual = lab.selection.range();
            let exact = lab.doc.copy(actual.clone(), usize::MAX).as_deref()
                == Some(lab.doc.slice(range.clone()).as_ref());
            (actual, exact)
        };
        self.checks += 1;
        if !exact || actual != range || top != Some(self.row) {
            self.mismatches += 1;
            if self.mismatches == 1 {
                println!("hold_first_error top={top:?} actual={actual:?} exact={exact}");
            }
        }
        if elapsed >= warm + seconds {
            println!(
                "hold_samples={} mismatches={} expected_row={}",
                self.checks, self.mismatches, self.row
            );
        }
    }
}

pub(super) fn pointer(window: &mut Window, cx: &mut App, step: u32, x: f32, y: f32) {
    let position = point(px(x), px(y));
    let button = MouseButton::Left;
    let modifiers = Modifiers::default();
    let event = match step {
        0 => PlatformInput::MouseDown(MouseDownEvent {
            position,
            button,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }),
        1 => PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: Some(button),
            modifiers,
        }),
        _ => PlatformInput::MouseUp(MouseUpEvent {
            position,
            button,
            modifiers,
            click_count: 1,
        }),
    };
    window.dispatch_event(event, cx);
}
pub(super) fn first_row(lab: &Lab, cx: &App) -> Option<usize> {
    match lab.mode {
        Mode::A => lab
            .editor
            .as_ref()
            .and_then(|ed| ed.read(cx).visible_row_range())
            .map(|r| r.start),
        Mode::B | Mode::Hex => Some(
            (-f32::from(lab.uniform.0.borrow().base_handle.offset().y) / lab.line_px()).round()
                as usize,
        ),
        Mode::C => Some(
            lab.offsets
                .partition_point(|&x| {
                    x <= (-f32::from(lab.variable.base_handle().offset().y)) as u64
                })
                .saturating_sub(1),
        ),
        Mode::Flow => Some(lab.flow.logical_scroll_top().item_ix),
        Mode::Empty => None,
    }
}
fn inspect(view: &Entity<Lab>, _window: &mut Window, cx: &mut App, stage: &str) {
    let lab = view.read(cx);
    let start = first_row(lab, cx);
    let selected = if let Some(ed) = &lab.editor {
        ed.read(cx).selected_text().to_string()
    } else {
        String::from_utf8_lossy(&lab.doc.slice(lab.selection.range())).into_owned()
    };
    let range = lab
        .editor
        .as_ref()
        .map_or_else(|| lab.selection.range(), |ed| ed.read(cx).selected_range());
    let exact = lab.doc.copy(range.clone(), usize::MAX).as_deref() == Some(selected.as_bytes());
    let excerpt = selected.chars().take(30).collect::<String>();
    println!(
        "stage={stage} first={start:?} source={range:?} exact={exact} selected_bytes={} head={excerpt:?}",
        selected.len()
    );
}
pub(super) fn schedule(view: Entity<Lab>, window: &mut Window, step: u32) {
    window.on_next_frame(move |w, cx| {
        match step {
            10 => inspect(&view, w, cx, "start"),
            11 => {
                println!("active={}", w.is_window_active());
            }
            12 => pointer(w, cx, 0, 55., 103.),
            16 => pointer(w, cx, 1, 140., 168.),
            18 => inspect(&view, w, cx, "moving"),
            20 => pointer(w, cx, 2, 140., 168.),
            25 => inspect(&view, w, cx, "drag"),
            30 => view.update(cx, |v, cx| v.jump(400, cx)),
            42 => inspect(&view, w, cx, "away"),
            45 => view.update(cx, |v, cx| v.jump(0, cx)),
            57 => {
                inspect(&view, w, cx, "back");
                view.update(cx, |v, cx| {
                    v.trace_drag = true;
                    cx.notify()
                });
            }
            62 => pointer(w, cx, 0, 55., 103.),
            64 => inspect(&view, w, cx, "second_down"),
            65 => pointer(w, cx, 1, 120., 268.),
            68 => inspect(&view, w, cx, "before_scroll"),
            70 => view.update(cx, |v, cx| v.jump(400, cx)),
            78 => inspect(&view, w, cx, "after_scroll"),
            80 => pointer(w, cx, 1, 140., 168.),
            83 => inspect(&view, w, cx, "before_release"),
            84 => pointer(w, cx, 2, 140., 168.),
            90 => {
                inspect(&view, w, cx, "cross_screen");
                view.update(cx, |v, cx| {
                    v.trace_drag = false;
                    cx.notify()
                });
            }
            95 => view.update(cx, |v, cx| v.jump(5000, cx)),
            106 => inspect(&view, w, cx, "jump_5000"),
            110..=309 if (step - 110).is_multiple_of(5) => {
                view.update(cx, |v, cx| {
                    let target = if v.mode == Mode::Hex {
                        Mode::B
                    } else {
                        Mode::Hex
                    };
                    v.switch_mode(target, w, cx);
                });
            }
            110..=309 if (step - 110) % 5 == 4 => inspect(&view, w, cx, "toggle"),
            310 => {
                cx.quit();
                return;
            }
            _ => {}
        }
        schedule(view, w, step + 1);
    });
}
