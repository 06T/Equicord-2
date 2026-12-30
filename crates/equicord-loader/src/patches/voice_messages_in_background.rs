use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::sync::{Mutex, OnceLock};

use serde_json::json;

use super::locate::functions_referencing;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Image, Slots};
use crate::utils::ops::{Op, Operand, Target};

const EVENT: &str = "equicord:voice-playback";

struct Layout {
    site: usize,
    render: usize,
    message: usize,
    playing: usize,
    position: usize,
}

static LAYOUT: OnceLock<Layout> = OnceLock::new();
static LAST: Mutex<Option<(u64, f64)>> = Mutex::new(None);

fn locate(image: &Image) -> Option<Layout> {
    let players = image.functions_in_file(b"discord-desktop-chat/src/voice_messages/player.rs");
    let mut matches = Vec::new();
    for view in functions_referencing(image, b"voice-message-rate") {
        for call in image.callers(view) {
            let Some((render, end)) = image.function_bounds(call) else {
                continue;
            };
            if !players.contains(&(render, end)) {
                continue;
            }
            let mut pauses = BTreeSet::new();
            let mut fields = BTreeSet::new();
            flow::walk::<()>(image, render, end, |ins, state| {
                match ins.op {
                    Op::Call(Target::Direct(target))
                        if state.argument(0) == Value::Argument(1) && state.argument(1) == Value::Argument(3) =>
                    {
                        pauses.insert(target);
                    }
                    Op::Load { mem, size, .. } => {
                        if let Value::Offset {
                            from: Holder::Argument(1),
                            offset,
                        } = state.address(mem, 0)
                        {
                            fields.insert((offset, size));
                        }
                    }
                    _ => {}
                }
                ControlFlow::Continue(())
            });
            for pause in pauses {
                let Some((_, limit)) = image.function_bounds(pause) else {
                    continue;
                };
                let mut playing = None;
                flow::walk::<()>(image, pause, limit, |ins, state| {
                    if let Op::Store {
                        src: Operand::Imm(0),
                        mem,
                        size: 1,
                        ..
                    } = ins.op
                        && let Value::Offset {
                            from: Holder::Argument(0),
                            offset,
                        } = state.address(mem, 0)
                        && fields.contains(&(offset, 1))
                    {
                        playing = Some(offset);
                    }
                    if let Op::Call(Target::Direct(report)) = ins.op
                        && let Some(playing) = playing
                        && let Value::Loaded {
                            from: Holder::Argument(0),
                            offset: message,
                            size: 8,
                        } = state.argument(1)
                        && let Value::Loaded {
                            from: Holder::Argument(0),
                            offset: position,
                            size: 8,
                        } = state.argument(5)
                        && [playing, message, position].into_iter().all(|n| n >= 0)
                        && fields.contains(&(position, 8))
                        && let Some((_, stop)) = image.function_bounds(report)
                    {
                        let mut found = false;
                        flow::walk::<()>(image, report, stop, |i, _| {
                            if let Op::Address { target, .. } = i.op
                                && let Some(serialize) = image.slot(target + 24, Slots::InImage)
                                && let Some((start, finish)) = image.function_bounds(serialize)
                                && start == serialize
                            {
                                let mut names = Vec::new();
                                flow::walk::<()>(image, start, finish, |op, _| {
                                    if let Op::Address { target, .. } = op.op {
                                        names.push(target)
                                    }
                                    ControlFlow::Continue(())
                                });
                                found |= names.len() >= 3
                                    && image.read(names[0], 10) == Some(b"message_id")
                                    && image.read(names[1], 19) == Some(b"total_duration_secs")
                                    && image.read(names[2], 17) == Some(b"end_duration_secs");
                            }
                            ControlFlow::Continue(())
                        });
                        if found {
                            matches.push((render, message, playing, position));
                        }
                    }
                    ControlFlow::Continue(())
                });
            }
        }
    }
    let [(render, message, playing, position)] = <[_; 1]>::try_from(matches).ok()?;
    let [site] = <[_; 1]>::try_from(image.callers(render)).ok()?;
    crate::utils::arguments::forwards(image, render, 4).ok()?;
    Some(Layout {
        site,
        render,
        message: message as usize,
        playing: playing as usize,
        position: position as usize,
    })
}

extern "C-unwind" fn render(out: usize, player: *const u8, window: usize, cx: usize) -> usize {
    let layout = LAYOUT.get().unwrap();
    type Render = extern "C-unwind" fn(usize, *const u8, usize, usize) -> usize;
    // SAFETY: the call forwards the output, borrowed voice player, window and context.
    let original: Render = unsafe { std::mem::transmute(layout.render) };
    let result = original(out, player, window, cx);
    if !crate::api::gateway::has_after(EVENT) {
        return result;
    }
    // SAFETY: the view and its pause handler read these fields on the same borrowed player.
    let (id, playing, position) = unsafe {
        (
            player.add(layout.message).cast::<u64>().read_unaligned(),
            player.add(layout.playing).read() == 1,
            player.add(layout.position).cast::<f64>().read_unaligned(),
        )
    };
    if id == 0 || !position.is_finite() || position < 0.0 {
        return result;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if playing {
        if last.is_some_and(|(message, time)| message == id && (time - position).abs() < 0.1) {
            return result;
        }
        *last = Some((id, position));
    } else if last.is_some_and(|(message, _)| message == id) {
        *last = None;
    } else {
        return result;
    }
    drop(last);
    let channel = crate::plugin_api::extensions::live_context().channel_id;
    crate::bridge::dispatch_event(
        EVENT,
        json!({"messageId":id.to_string(),"channelId":channel.to_string(),"playing":playing,"position":position}),
    );
    result
}

pub fn install(image: &Image) -> String {
    let Some(layout) = locate(image) else {
        return "voice playback: player not found".into();
    };
    let site = layout.site;
    match crate::utils::hook::replace_direct_call(image, site, layout.render, render as *const () as usize, || {
        LAYOUT.set(layout).map_err(|_| "voice player already installed")
    }) {
        Ok(()) => format!("voice playback at {site:#x}"),
        Err(e) => format!("voice playback: {e}"),
    }
}

#[test]
fn locates_background_voice_player() {
    use crate::utils::pins::{Offset, Pins};
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let layout = locate(&image).unwrap();
    let mut pins = Pins::open(&image, "voice_playback");
    pins.address("site", layout.site);
    pins.address("render", layout.render);
    pins.pin("message_offset", Some(Offset(layout.message)));
    pins.pin("playing_offset", Some(Offset(layout.playing)));
    pins.pin("position_offset", Some(Offset(layout.position)));
}
