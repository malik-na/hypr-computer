//! #170: an install that stops partway — a full disk mid-copy, Ctrl-C,
//! SIGTERM, SIGHUP — leaves the previous version fully in place: a v1.x
//! update its old binaries (all one version) and units, a fresh install
//! nothing, the v0.8 → v1.0 cutover v0.8 (put back from `<dir>.prev` when
//! v0.8's installer had moved it aside). Interface: tests/install/README.md,
//! "170-2: an interrupted install changes nothing".
#![forbid(unsafe_code)]

#[path = "../support/mod.rs"]
mod support;

#[path = "../spec40/mod.rs"]
mod spec40;

#[path = "../spec170/mod.rs"]
mod spec170;

use spec40::Lab;
use spec170::interrupt::{
    SKIP, assert_disk_full_hit, assert_interrupted, assert_says_restored, bash, disk_fakes,
    disk_full_after, interrupt_at, run_in_group, run_interrupted_on_change, v08,
    v08_hands_over_prev_dir,
};
use spec170::{assert_same, checkout_script, installed, installed_script, machine, seed_clients};

/// v1.0.0 installed with every client; v1.0.1 published as the latest.
fn v1_with_an_update(lab: &Lab) {
    seed_clients(lab);
    installed(lab);
    lab.publish("v1.0.1", &[], true, true);
}

/// `hypr-computer update`'s installer run.
fn update(lab: &Lab) -> std::process::Command {
    bash(lab, &installed_script(lab), &["--update"])
}

#[test]
fn a_full_disk_mid_update_leaves_the_previous_version() {
    let lab = Lab::for_installer();
    disk_fakes(&lab);
    v1_with_an_update(&lab);
    let before = machine(&lab, &SKIP);
    disk_full_after(&lab, 2);

    let ran = run_in_group(&lab, update(&lab));

    assert_disk_full_hit(&lab, &ran);
    assert!(
        !ran.success(),
        "a failed copy fails the update\n{}",
        ran.said()
    );
    assert_says_restored(&ran);
    assert_same(
        &before,
        &machine(&lab, &SKIP),
        "a failed copy must leave v1.0.0 fully in place (binaries all v1.0.0's, units, no temp file)",
    );
}

#[test]
fn ctrl_c_sigterm_or_sighup_during_an_update_leaves_the_previous_version() {
    for signal in ["INT", "TERM", "HUP"] {
        let lab = Lab::for_installer();
        v1_with_an_update(&lab);
        let before = machine(&lab, &SKIP);
        // In the self-check: the new files are in place by then.
        interrupt_at(&lab, "is-active", signal, "check");

        let ran = run_in_group(&lab, update(&lab));

        assert_interrupted(&lab, &ran);
        assert!(
            !ran.success(),
            "SIG{signal}: the update must fail\n{}",
            ran.said()
        );
        assert_says_restored(&ran);
        assert_same(
            &before,
            &machine(&lab, &SKIP),
            &format!("SIG{signal} mid-update must leave v1.0.0 fully in place"),
        );
    }
}

#[test]
fn ctrl_c_in_the_middle_of_the_copies_leaves_the_previous_version() {
    let lab = Lab::for_installer();
    v1_with_an_update(&lab);
    let before = machine(&lab, &SKIP);

    let (ran, sent) = run_interrupted_on_change(&lab, update(&lab), &lab.lib());

    assert!(
        sent,
        "the update never changed {}\n{}",
        lab.lib().display(),
        ran.said()
    );
    assert!(
        !ran.success(),
        "Ctrl-C must fail the update\n{}",
        ran.said()
    );
    assert_same(
        &before,
        &machine(&lab, &SKIP),
        "Ctrl-C mid-copy must leave v1.0.0 fully in place (no mixed versions, no temp file)",
    );
}

#[test]
fn an_interrupted_fresh_install_leaves_nothing() {
    for (how, disk) in [("Ctrl-C", false), ("a full disk", true)] {
        let lab = Lab::for_installer();
        seed_clients(&lab);
        lab.publish("v1.0.0", &[], false, true);
        let before = machine(&lab, &SKIP);
        if disk {
            disk_fakes(&lab);
            disk_full_after(&lab, 2);
        } else {
            interrupt_at(&lab, "is-active", "INT", "check");
        }

        let ran = run_in_group(
            &lab,
            bash(
                &lab,
                &checkout_script(),
                &["--yes", "--no-system", spec170::ALL],
            ),
        );

        if disk {
            assert_disk_full_hit(&lab, &ran);
        } else {
            assert_interrupted(&lab, &ran);
        }
        assert!(
            !ran.success(),
            "{how}: the install must fail\n{}",
            ran.said()
        );
        assert_same(
            &before,
            &machine(&lab, &SKIP),
            &format!("{how} during a fresh install must leave nothing of it"),
        );
        assert!(
            !lab.runtime_files().exists(),
            "{how}: {} is left",
            lab.runtime_files().display()
        );
    }
}

#[test]
fn an_interrupted_cutover_puts_v08_back_from_where_its_installer_moved_it() {
    for (how, disk) in [("Ctrl-C", false), ("a full disk", true)] {
        let lab = Lab::for_installer();
        v08(&lab);
        lab.publish("v1.0.0", &[], false, true);
        let before = machine(&lab, &SKIP);
        let handed_over = v08_hands_over_prev_dir(&lab);
        if disk {
            disk_fakes(&lab);
            disk_full_after(&lab, 2);
        } else {
            interrupt_at(&lab, "is-active", "INT", "check");
        }

        let ran = run_in_group(&lab, handed_over);

        if disk {
            assert_disk_full_hit(&lab, &ran);
        } else {
            assert_interrupted(&lab, &ran);
        }
        assert!(
            !ran.success(),
            "{how}: the cutover must fail\n{}",
            ran.said()
        );
        assert_says_restored(&ran);
        assert_same(
            &before,
            &machine(&lab, &SKIP),
            &format!(
                "{how} mid-cutover must put v0.8 back in {} as it was (no .prev left, nothing of v1.0)",
                lab.data_dir().display()
            ),
        );
        assert!(
            !lab.runtime_files().exists(),
            "{how}: {} is left",
            lab.runtime_files().display()
        );
    }
}

#[test]
fn ctrl_c_during_a_cutover_run_directly_leaves_v08() {
    let lab = Lab::for_installer();
    v08(&lab);
    lab.publish("v1.0.0", &[], false, true);
    let before = machine(&lab, &SKIP);
    interrupt_at(&lab, "is-active", "INT", "check");

    let ran = run_in_group(
        &lab,
        bash(&lab, &checkout_script(), &["--yes", "--no-system"]),
    );

    assert_interrupted(&lab, &ran);
    assert!(!ran.success(), "{}", ran.said());
    assert_says_restored(&ran);
    assert_same(
        &before,
        &machine(&lab, &SKIP),
        "Ctrl-C mid-cutover must leave v0.8 as it was, and nothing of v1.0",
    );
}
