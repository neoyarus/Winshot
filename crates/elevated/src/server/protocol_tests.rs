//! Real local Windows pipe, release verification, request and response
//! framing. The harness deliberately substitutes a synthetic action sink.
use super::*;
use crate::{
    client,
    pipe::tests::pair,
    trust::tests::Fixture,
    wire::{Event, Hotkey, Request},
};
use std::thread;

fn verify_round_trip(f: &Fixture) {
    let (app, helper) = pair();
    let digest = f.verified().unwrap().sha256;
    thread::scope(|scope| {
        scope.spawn(move || {
            let checked = authorize(&helper, &f.app, &f.keys).unwrap();
            helper
                .write(
                    &Welcome::Ready {
                        version: wire::VERSION,
                        sha256: checked.sha256,
                    },
                    handshake(),
                )
                .unwrap();
            let (send, receive) = bounded(4);
            let result = helper.run(receive, |request: Request| {
                request.check()?;
                let Request::Hotkeys { token, keys } = request else {
                    anyhow::bail!("unexpected command")
                };
                assert_eq!(keys.len(), 1);
                send.try_send(Event::Hotkey {
                    token,
                    id: keys[0].id,
                })
                .unwrap();
                Ok(())
            });
            assert!(result.is_err());
        });
        let Welcome::Ready { version, sha256 } = client::exchange(&app, &f.signed).unwrap() else {
            panic!()
        };
        assert_eq!(version, wire::VERSION);
        assert_eq!(sha256, digest);
        for token in 1..=32 {
            let keys = vec![Hotkey {
                id: 9,
                key: 0x2c,
                modifiers: 0,
            }];
            app.write(&Request::Hotkeys { token, keys }, handshake())
                .unwrap();
            let Event::Hotkey {
                token: returned,
                id,
            } = app.read::<Event>(handshake()).unwrap()
            else {
                panic!()
            };
            assert_eq!((returned, id), (token, 9));
        }
        drop(app);
    });
}

#[test]
fn signed_release_and_two_way_session_over_windows_pipe() {
    verify_round_trip(&Fixture::new());
}

#[test]
#[ignore = "requires a packaged Winshot payload"]
fn verify_packaged_binaries_over_windows_pipe() {
    let package =
        std::env::var_os("WINSHOT_TEST_RELEASE").expect("Run scripts/test-package.ps1 -Native");
    let f = Fixture::build(Some(Path::new(&package)), crate::VERSION, b"");
    // The temporary test signature must never authorize production setup.
    assert!(Verified::verify(&f.app, &f.signed, None).is_err());
    verify_round_trip(&f);
}

#[test]
fn wrong_protocol_wrong_signature_and_requests_before_hello_are_rejected() {
    let f = Fixture::new();
    let (app, helper) = pair();
    app.write(&Hello { version: u16::MAX }, handshake())
        .unwrap();
    assert!(authorize(&helper, &f.app, &f.keys).is_err());
    let (app, helper) = pair();
    app.write(&Request::Activate { window: 1 }, handshake())
        .unwrap();
    assert!(authorize(&helper, &f.app, &f.keys).is_err());
    let (app, helper) = pair();
    thread::scope(|scope| {
        scope.spawn(move || {
            assert!(authorize(&helper, &f.app, &TrustedKeys::embedded()).is_err());
            helper
                .write(
                    &Welcome::Refused {
                        reason: "Untrusted test release".into(),
                    },
                    handshake(),
                )
                .unwrap();
        });
        assert!(matches!(
            client::exchange(&app, &f.signed).unwrap(),
            Welcome::Refused { .. }
        ));
    });
}
