//! `SET_TX_POWER` and `GET_TX_POWER` in the radio task: the power reaches the
//! chip, a refused one is undone, and both report the power in use.

mod common;

use common::{Shared, calls, drain_reports, run_shared, send_cmd, send_request, serial};
use core::cell::RefCell;
use core::pin::pin;
use embassy_futures::poll_once;
use grc_board::bus::Bus;
use grc_board::radio_task::run;
use grc_fprime::{Event, Telemetry};
use grc_radio::fake::{BOOT_TX_POWER_DBM, Call, FakeRadio};
use grc_stick::config::BOOT_FREQUENCY_HZ;
use grc_stick::control::{RadioOp, Report};

fn after_set_tx_power(dbm: i8, fail: bool) -> (RefCell<FakeRadio>, Bus) {
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_set_tx_power_to = fail.then_some(dbm);
    let radio = RefCell::new(fake);
    send_request(&bus, 5, RadioOp::SetTxPower(dbm), u64::MAX);
    run_shared(&radio, &bus, 1, 0);
    (radio, bus)
}

fn tx_power_reports(reports: &[Report]) -> Vec<Report> {
    reports
        .iter()
        .copied()
        .filter(|r| {
            matches!(
                r,
                Report::Event(Event::TxPower { .. }) | Report::Telemetry(Telemetry::TxPower(_))
            )
        })
        .collect()
}

#[test]
fn a_new_tx_power_reaches_the_chip_and_reception_restarts() {
    let _clock = serial();
    let (radio, bus) = after_set_tx_power(-9, false);
    assert_eq!(
        calls(&radio),
        [
            Call::Init,
            Call::StartRx,
            Call::SetTxPower(-9),
            Call::StartRx
        ]
    );
    assert_eq!(bus.radio_reply.try_take(), Some((5, true)));
}

#[test]
fn the_radio_boots_reporting_its_power_and_reports_each_new_one() {
    let _clock = serial();
    let (_radio, bus) = after_set_tx_power(-9, false);
    assert_eq!(
        tx_power_reports(&drain_reports(&bus)),
        [
            Report::Telemetry(Telemetry::TxPower(BOOT_TX_POWER_DBM)),
            Report::Event(Event::TxPower { dbm: -9 }),
            Report::Telemetry(Telemetry::TxPower(-9)),
        ]
    );
}

#[test]
fn a_refused_tx_power_goes_back_to_the_boot_one_and_is_not_reported() {
    let _clock = serial();
    let (radio, bus) = after_set_tx_power(-9, true);
    assert_eq!(
        calls(&radio),
        [
            Call::Init,
            Call::StartRx,
            Call::SetTxPower(-9),
            Call::SetTxPower(BOOT_TX_POWER_DBM),
            Call::StartRx
        ]
    );
    assert_eq!(bus.radio_reply.try_take(), Some((5, false)));
    assert_eq!(
        tx_power_reports(&drain_reports(&bus)),
        [Report::Telemetry(Telemetry::TxPower(BOOT_TX_POWER_DBM))]
    );
}

#[test]
fn get_tx_power_reports_the_confirmed_power_not_a_refused_one() {
    let _clock = serial();
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_set_tx_power_to = Some(0);
    let radio = RefCell::new(fake);
    let mut task = pin!(run(Shared(&radio), &bus, BOOT_FREQUENCY_HZ));
    assert!(poll_once(task.as_mut()).is_pending());
    let mut answer = |op| {
        drain_reports(&bus);
        let ok = send_cmd(&mut task, &bus, 1, op);
        (ok, tx_power_reports(&drain_reports(&bus)))
    };
    let power = |dbm| {
        vec![
            Report::Event(Event::TxPower { dbm }),
            Report::Telemetry(Telemetry::TxPower(dbm)),
        ]
    };
    assert_eq!(
        answer(RadioOp::GetTxPower),
        (true, power(BOOT_TX_POWER_DBM))
    );
    assert_eq!(answer(RadioOp::SetTxPower(10)), (true, power(10)));
    assert_eq!(answer(RadioOp::SetTxPower(0)), (false, vec![]));
    assert_eq!(answer(RadioOp::GetTxPower), (true, power(10)));
}

#[test]
fn a_radio_that_never_started_reports_no_power_and_fails_get_tx_power() {
    let _clock = serial();
    let bus = Bus::new();
    let mut fake = FakeRadio::new();
    fake.fail_init = u8::MAX;
    let radio = RefCell::new(fake);
    send_request(&bus, 3, RadioOp::GetTxPower, u64::MAX);
    run_shared(&radio, &bus, 4, 200);
    assert_eq!(bus.radio_reply.try_take(), Some((3, false)));
    assert_eq!(tx_power_reports(&drain_reports(&bus)), []);
}
