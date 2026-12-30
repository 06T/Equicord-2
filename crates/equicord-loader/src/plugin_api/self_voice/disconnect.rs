use std::collections::BTreeSet;
use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::ops::ControlFlow;

use super::Voice;
use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Cond, Op, Reg, Target};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Disconnect {
    pub(super) leave: usize,
    pub(super) drop_result: usize,
}

pub(super) fn locate(image: &Image, snapshot: usize) -> Option<Disconnect> {
    if image.arm64 {
        return None;
    }
    let [owner] = functions_referencing(image, b"voice: another window joined a call; leaving ours")
        .into_iter()
        .collect::<Vec<_>>()[..]
    else {
        return None;
    };
    let calls = image.branches_of(owner, Callees::CODE_CALLS);
    let mut common: BTreeSet<_> = calls.iter().map(|&(_, target)| target).collect();
    for label in [b"afk disconnect".as_slice(), b"call transfer remote disconnect"] {
        let shared: BTreeSet<_> = functions_referencing(image, label)
            .into_iter()
            .flat_map(|f| image.callees(f, Callees::CODE_CALLS))
            .collect();
        common.retain(|target| shared.contains(target));
    }

    let mut client = None;
    let mut output = None;
    let mut skip = None;
    let mut cleanup = None;
    let mut found = Vec::new();
    flow::walk::<()>(image, owner, image.function_bounds(owner)?.1, |i, state| {
        if let Some((to, disconnect)) = cleanup
            && (i.at == to || i.op == Op::Jump(Target::Direct(to)))
        {
            found.push(disconnect);
            cleanup = None;
        }
        if let Some((_, buffer)) = output
            && let Op::Branch(to) = i.op
            && let Some(test) = state.test(i)
            && test.cond == Cond::Equal
            && test.rhs == Value::Constant(u64::MAX)
            && test.lhs
                == (Value::Loaded {
                    from: Holder::Stack,
                    offset: buffer,
                    size: 4,
                })
        {
            skip = Some(to);
        }
        if !matches!(i.op, Op::Call(_)) {
            return ControlFlow::Continue(());
        }
        let Some(&(_, target)) = calls.iter().find(|&&(site, _)| site == i.at) else {
            return ControlFlow::Continue(());
        };
        cleanup = None;
        if let Some((leave, buffer)) = output.take()
            && let Some(to) = skip.take()
            && state.argument(0) == Value::Stack(buffer)
        {
            cleanup = Some((
                to,
                Disconnect {
                    leave,
                    drop_result: target,
                },
            ));
        }
        if target == snapshot
            && let value @ Value::Offset {
                from: Holder::Argument(0),
                ..
            } = state.argument(1)
        {
            client = Some(value);
        } else if client == Some(state.argument(1))
            && common.contains(&target)
            && let Value::Stack(buffer) = state.argument(0)
        {
            output = Some((target, buffer));
        }
        ControlFlow::Continue(())
    });
    let [disconnect] = found[..] else { return None };
    let (start, end) = image.function_bounds(disconnect.drop_result)?;
    flow::walk(image, start, end, |i, state| {
        if let Op::Load { mem, size: 4, .. } = i.op
            && state.address(mem, 0) == Value::Argument(0)
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })?;
    let leave = disconnect.leave;
    arguments::forwards(image, leave, 2).ok()?;
    let mut writes = Vec::new();
    let mut returned = false;
    flow::walk::<()>(image, leave, image.function_bounds(leave)?.1, |i, state| {
        if let Op::Store { mem, size, .. } = i.op {
            match state.address(mem, 0) {
                Value::Argument(0) => writes.push((0, size)),
                Value::Offset {
                    from: Holder::Argument(0),
                    offset,
                } => writes.push((offset, size)),
                _ => {}
            }
        }
        returned |= matches!(i.op, Op::Return) && state.value(Reg(0)) == Value::Argument(0);
        ControlFlow::Continue(())
    });
    writes.sort_unstable();
    (returned && writes.into_iter().eq((0..8).map(|n| (n * 16, 16)))).then_some(disconnect)
}

impl Disconnect {
    pub(super) fn run(self, voice: &Voice, app: *mut c_void) {
        // SAFETY: the voice global lends the same client used by the settings snapshot for this app callback.
        let client = unsafe {
            let global: extern "C" fn(*mut c_void) -> *const c_void = std::mem::transmute(voice.global);
            let base = global(app);
            if base.is_null() {
                return;
            }
            base.byte_add(voice.client)
        };
        let mut result = MaybeUninit::<[u128; 8]>::uninit();
        // SAFETY: the located call fills 128 bytes. Phoenix drops the result unless its first word is -1.
        unsafe {
            let leave: extern "C" fn(*mut u128, *const c_void) -> *mut u128 = std::mem::transmute(self.leave);
            let out = result.as_mut_ptr().cast::<u128>();
            leave(out, client);
            if out.cast::<u32>().read() != u32::MAX {
                let drop_result: extern "C" fn(*mut u128) = std::mem::transmute(self.drop_result);
                drop_result(out);
            }
        }
    }
}

#[test]
fn disconnect_uses_the_voice_client_and_releases_only_owned_results() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static CALLS: AtomicUsize = AtomicUsize::new(0);
    static DROPS: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn global(app: *mut c_void) -> *const c_void {
        app
    }

    extern "C" fn leave(out: *mut u128, client: *const c_void) -> *mut u128 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the fixture passes the second word of the mock global and a fresh result buffer.
        unsafe { out.cast::<u32>().write(client.cast::<u32>().read()) };
        out
    }

    extern "C" fn drop_result(_: *mut u128) {
        DROPS.fetch_add(1, Ordering::Relaxed);
    }

    let disconnect = Disconnect {
        leave: leave as *const () as usize,
        drop_result: drop_result as *const () as usize,
    };
    let voice = Voice {
        disconnect: Some(disconnect),
        global: global as *const () as usize,
        client: size_of::<u32>(),
        mute: 0,
        deaf: 0,
        toggle_mute: 0,
        toggle_deafen: 0,
    };
    disconnect.run(&voice, std::ptr::null_mut());
    let mut app = [0_u32, u32::MAX];
    disconnect.run(&voice, app.as_mut_ptr().cast());
    assert_eq!(CALLS.load(Ordering::Relaxed), 1);
    assert_eq!(DROPS.load(Ordering::Relaxed), 0);
    app[1] = 4;
    disconnect.run(&voice, app.as_mut_ptr().cast());
    assert_eq!(CALLS.load(Ordering::Relaxed), 2);
    assert_eq!(DROPS.load(Ordering::Relaxed), 1);
}
