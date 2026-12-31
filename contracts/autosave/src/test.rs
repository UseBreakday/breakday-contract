extern crate std;
use super::*;
use breakday_vaults::{Plan, Rule, VaultsContract, VaultsContractClient};
use soroban_sdk::{
    testutils::{Address as _, Ledger as _},
    token::{StellarAssetClient, TokenClient},
    String,
};

const DAY: u64 = 86_400;
const START: u64 = 1_800_000_000;
const USDC: i128 = 10_000_000;
const UNTIL: u32 = 3_000;

struct Setup<'a> {
    env: Env,
    auto: AutoSaveContractClient<'a>,
    vaults: VaultsContractClient<'a>,
    token: TokenClient<'a>,
    ada: Address,
}

fn setup<'a>() -> Setup<'a> {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(START);
    let sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let vaults = env.register(VaultsContract, (sac.address(), 2 * DAY, USDC));
    let auto = env.register(AutoSaveContract, (sac.address(), vaults.clone()));
    let ada = Address::generate(&env);
    StellarAssetClient::new(&env, &sac.address()).mint(&ada, &(1_000 * USDC));
    Setup {
        auto: AutoSaveContractClient::new(&env, &auto),
        vaults: VaultsContractClient::new(&env, &vaults),
        token: TokenClient::new(&env, &sac.address()),
        ada,
        env,
    }
}

impl Setup<'_> {
    /// Ada's vault for 100 days with $100 in it, taking money from others.
    fn vault(&self, rule: Rule) -> u32 {
        let plan = Plan {
            name: String::from_str(&self.env, "Rent"),
            kind: 0,
            rule,
            target: 900 * USDC,
            open_at: START + 100 * DAY,
        };
        let id = self.vaults.create(&self.ada, &plan, &(100 * USDC));
        self.vaults.set_accepting(&self.ada, &id, &true);
        id
    }
    /// $1 a day, ten times.
    fn start(&self, id: u32) {
        self.auto.start(&self.ada, &id, &USDC, &DAY, &10, &UNTIL);
    }
    fn at(&self, seconds: u64) {
        self.env.ledger().set_timestamp(START + seconds);
    }
    fn allowed(&self) -> i128 {
        self.token.allowance(&self.ada, &self.auto.address)
    }
    fn saved(&self, id: u32) -> i128 {
        self.vaults.get(&self.ada, &id).balance
    }
}

#[test]
fn saves_once_a_day_and_no_more() {
    for rule in [
        Rule::Flexible,
        Rule::Wait,
        Rule::Emergency(25),
        Rule::Strict,
    ] {
        let s = setup();
        let id = s.vault(rule);
        s.start(id);
        assert_eq!(s.allowed(), 10 * USDC);
        assert_eq!(s.auto.run(&s.ada, &id), 101 * USDC);
        s.at(DAY - 1);
        assert_eq!(s.auto.try_run(&s.ada, &id), Err(Ok(Error::TooSoon)));
        s.at(DAY);
        assert_eq!(s.auto.run(&s.ada, &id), 102 * USDC);
        // Missed days are not caught up.
        s.at(5 * DAY);
        assert_eq!(s.auto.run(&s.ada, &id), 103 * USDC);
        assert_eq!(s.auto.try_run(&s.ada, &id), Err(Ok(Error::TooSoon)));
        assert_eq!(s.allowed(), 7 * USDC);
        assert_eq!(s.token.balance(&s.ada), 897 * USDC);
        assert_eq!(s.token.balance(&s.vaults.address), 103 * USDC);
        assert_eq!(s.token.balance(&s.auto.address), 0);
    }
}

#[test]
fn ends_after_the_last_time() {
    let s = setup();
    let id = s.vault(Rule::Strict);
    s.auto.start(&s.ada, &id, &USDC, &DAY, &2, &UNTIL);
    s.auto.run(&s.ada, &id);
    s.at(DAY);
    s.auto.run(&s.ada, &id);
    assert_eq!(s.auto.get(&s.ada, &id), None);
    assert_eq!(s.allowed(), 0);
    assert_eq!(s.auto.try_run(&s.ada, &id), Err(Ok(Error::NoAutoSave)));
}

#[test]
fn moves_nothing_when_the_vault_will_not_take_it() {
    let s = setup();
    let id = s.vault(Rule::Wait);
    s.start(id);
    s.vaults.set_accepting(&s.ada, &id, &false);
    assert!(s.auto.try_run(&s.ada, &id).is_err());
    s.vaults.set_accepting(&s.ada, &id, &true);
    s.vaults.ask_early(&s.ada, &id);
    assert!(s.auto.try_run(&s.ada, &id).is_err());
    s.vaults.cancel_early(&s.ada, &id);
    s.at(100 * DAY);
    assert!(s.auto.try_run(&s.ada, &id).is_err());
    // A refused saving changes nothing.
    assert_eq!(s.saved(id), 100 * USDC);
    assert_eq!(s.allowed(), 10 * USDC);
    assert_eq!(s.auto.get(&s.ada, &id).unwrap().left, 10);
}

#[test]
fn stopping_keeps_the_approval_other_vaults_need() {
    let s = setup();
    let (a, b) = (s.vault(Rule::Wait), s.vault(Rule::Wait));
    s.start(a);
    s.start(b);
    assert_eq!(s.allowed(), 20 * USDC);
    // Starting again replaces, it doesn't add.
    s.start(a);
    assert_eq!(s.allowed(), 20 * USDC);
    s.auto.stop(&s.ada, &a, &UNTIL);
    assert_eq!(s.allowed(), 10 * USDC);
    assert_eq!(s.auto.try_run(&s.ada, &a), Err(Ok(Error::NoAutoSave)));
    assert_eq!(s.auto.run(&s.ada, &b), 101 * USDC);
    assert_eq!(
        s.auto.try_stop(&s.ada, &a, &UNTIL),
        Err(Ok(Error::NoAutoSave))
    );
}

#[test]
fn refuses_bad_schedules() {
    let s = setup();
    let id = s.vault(Rule::Wait);
    for (amount, every, times, error) in [
        (USDC - 1, DAY, 10, Error::TooSmall),
        (USDC, DAY - 1, 10, Error::BadSchedule),
        (USDC, DAY, 0, Error::BadSchedule),
        (USDC, DAY, 181, Error::BadSchedule),
    ] {
        assert_eq!(
            s.auto
                .try_start(&s.ada, &id, &amount, &every, &times, &UNTIL),
            Err(Ok(error))
        );
    }
}

#[test]
fn only_the_owner_starts_or_stops_and_anyone_runs() {
    let s = setup();
    let id = s.vault(Rule::Wait);
    s.start(id);
    // No signatures at all from here on.
    s.env.set_auths(&[]);
    assert_eq!(s.auto.run(&s.ada, &id), 101 * USDC);
    assert!(s
        .auto
        .try_start(&s.ada, &id, &(50 * USDC), &DAY, &1, &UNTIL)
        .is_err());
    assert!(s.auto.try_stop(&s.ada, &id, &UNTIL).is_err());
}
