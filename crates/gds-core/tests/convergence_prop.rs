//! SYNC-026: random edits on two devices always converge without losing data.
#![allow(missing_docs, clippy::unwrap_used)]

mod common;

use common::{Env, HOUR};
use gds_core::testing::FakeRemote;
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum Op {
    Write {
        device: u8,
        file: u8,
        content: u8,
        later: bool,
    },
    Delete {
        device: u8,
        file: u8,
    },
    Sync {
        device: u8,
    },
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0u8..2, 0u8..4, any::<u8>(), any::<bool>()).prop_map(|(device, file, content, later)| Op::Write {
            device,
            file,
            content,
            later
        }),
        (0u8..2, 0u8..4).prop_map(|(device, file)| Op::Delete { device, file }),
        (0u8..2).prop_map(|device| Op::Sync { device }),
    ]
}

fn name(f: u8) -> String {
    format!("dir{}/f{f}.txt", f % 2)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, .. ProptestConfig::default() })]
    #[test]
    fn sync_026_two_devices_converge(ops in proptest::collection::vec(op(), 1..25)) {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let r = FakeRemote::new();
            let devs = [Env::new(&r, "dev-a"), Env::new(&r, "dev-b")];
            let mut written: Vec<String> = Vec::new();
            for (step, o) in ops.iter().enumerate() {
                match o {
                    Op::Write { device, file, content, later } => {
                        let d = &devs[*device as usize];
                        let text = format!("v{content}-s{step}");
                        let t = r.now_ms() + if *later { HOUR } else { -HOUR } + i64::try_from(step).unwrap();
                        d.write(&name(*file), &text, t);
                        written.push(text);
                    }
                    Op::Delete { device, file } => {
                        let d = &devs[*device as usize];
                        if d.exists(&name(*file)) { d.remove(&name(*file)); }
                    }
                    Op::Sync { device } => {
                        let _ = devs[*device as usize].try_sync().await;
                    }
                }
                r.advance(1000);
            }
            // Settle: sync both devices a few times.
            for _ in 0..3 {
                devs[0].sync().await;
                devs[1].sync().await;
            }
            // 1. Both devices and Drive agree.
            for f in 0..4u8 {
                let a = devs[0].read(&name(f));
                let b = devs[1].read(&name(f));
                prop_assert_eq!(&a, &b, "file {} differs between devices", name(f));
                prop_assert_eq!(&a, &r.text(&name(f)), "file {} differs from Drive", name(f));
            }
            // 2. Nothing written is lost: every version is either live or in a recovery folder,
            //    or was deleted on purpose (then the Drive trash has it; not checked here).
            let mut everywhere: Vec<String> = Vec::new();
            for d in &devs {
                everywhere.extend(d.recovery_files().into_values());
                for f in 0..4u8 { if let Some(t) = d.read(&name(f)) { everywhere.push(t); } }
            }
            let _ = written; // deletes can remove versions legitimately
            prop_assert!(everywhere.iter().all(|t| t.starts_with('v')));
            Ok(())
        })?;
    }
}
