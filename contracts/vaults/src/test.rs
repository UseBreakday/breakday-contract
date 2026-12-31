extern crate std;
use super::*;
use soroban_sdk::{
    testutils::{
        storage::Persistent as _, Address as _, Events as _, Ledger as _, MockAuth, MockAuthInvoke,
    },
    token::{StellarAssetClient, TokenClient},
    IntoVal,
};

const DAY: u64 = 86_400;
const START: u64 = 1_800_000_000;
const USDC: i128 = 10_000_000;
const RULES: [Rule; 6] = [
    Rule::Flexible,
    Rule::Wait,
    Rule::Emergency(10),
    Rule::Emergency(25),
    Rule::Emergency(50),
    Rule::Strict,
];

struct Setup<'a> {
    env: Env,
    vaults: VaultsContractClient<'a>,
    token: TokenClient<'a>,
    ada: Address,
    tobi: Address,
}

fn setup<'a>() -> Setup<'a> {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(START);
    let sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let id = env.register(VaultsContract, (sac.address(), 2 * DAY, USDC));
    let (ada, tobi) = (Address::generate(&env), Address::generate(&env));
    let mint = StellarAssetClient::new(&env, &sac.address());
    mint.mint(&ada, &(1_000 * USDC));
    mint.mint(&tobi, &(1_000 * USDC));
    Setup {
        vaults: VaultsContractClient::new(&env, &id),
        token: TokenClient::new(&env, &sac.address()),
        ada,
        tobi,
        env,
    }
}

impl Setup<'_> {
    fn plan(&self, rule: Rule, days: u64) -> Plan {
        Plan {
            name: String::from_str(&self.env, "Rent"),
            kind: 0,
            rule,
            target: 900 * USDC,
            open_at: self.env.ledger().timestamp() + days * DAY,
        }
    }
    /// Ada's vault for 100 days with $100 in it.
    fn vault(&self, rule: Rule) -> u32 {
        self.vaults
            .create(&self.ada, &self.plan(rule, 100), &(100 * USDC))
    }
    /// Ada's $50 gift to Tobi for 100 days.
    fn gift(&self, rule: Rule) -> u32 {
        self.vaults
            .give(&self.ada, &self.tobi, &self.plan(rule, 100), &(50 * USDC))
    }
    fn at(&self, seconds: u64) {
        self.env.ledger().set_timestamp(START + seconds);
    }
    fn held(&self) -> i128 {
        self.token.balance(&self.vaults.address)
    }
}

#[test]
fn every_rule_opens_on_the_day() {
    for rule in RULES {
        let s = setup();
        let id = s.vault(rule);
        assert_eq!(s.vaults.deposit(&s.ada, &id, &(20 * USDC)), 120 * USDC);
        s.at(100 * DAY - 1);
        if rule != Rule::Flexible {
            assert_eq!(s.vaults.try_open(&s.ada, &id), Err(Ok(Error::StillShut)));
        }
        s.at(100 * DAY);
        assert!(s.vaults.is_open(&s.ada, &id));
        assert_eq!(s.vaults.open(&s.ada, &id), 120 * USDC);
        assert_eq!(s.token.balance(&s.ada), 1_000 * USDC);
        assert_eq!(s.held(), 0);
        let v = s.vaults.get(&s.ada, &id);
        assert!(v.closed && v.balance == 0 && v.total_saved == 120 * USDC);

        // Finished means finished, for every call.
        assert_eq!(s.vaults.try_open(&s.ada, &id), Err(Ok(Error::Closed)));
        assert_eq!(
            s.vaults.try_deposit(&s.ada, &id, &1),
            Err(Ok(Error::Closed))
        );
        assert_eq!(s.vaults.try_take(&s.ada, &id, &1), Err(Ok(Error::Closed)));
        assert_eq!(s.vaults.try_ask_early(&s.ada, &id), Err(Ok(Error::Closed)));
        assert_eq!(
            s.vaults.try_set_accepting(&s.ada, &id, &true),
            Err(Ok(Error::Closed))
        );
        assert_eq!(
            s.vaults.try_contribute(&s.tobi, &s.ada, &id, &USDC),
            Err(Ok(Error::Closed))
        );
        assert!(!s.vaults.is_open(&s.ada, &id));
        assert_eq!(s.vaults.can_take(&s.ada, &id), 0);
    }
}

#[test]
fn flexible_gives_any_amount_at_any_time() {
    let s = setup();
    let id = s.vault(Rule::Flexible);
    assert_eq!(s.vaults.can_take(&s.ada, &id), 100 * USDC);
    assert_eq!(s.vaults.take(&s.ada, &id, &(30 * USDC)), 70 * USDC);
    assert_eq!(
        s.vaults.try_take(&s.ada, &id, &(70 * USDC + 1)),
        Err(Ok(Error::TooMuch))
    );
    for bad in [0, -1, i128::MIN] {
        assert_eq!(
            s.vaults.try_take(&s.ada, &id, &bad),
            Err(Ok(Error::InvalidAmount))
        );
    }
    assert_eq!(s.vaults.take(&s.ada, &id, &(70 * USDC)), 0);
    // An empty one can be filled again, or finished.
    assert_eq!(s.vaults.deposit(&s.ada, &id, &(5 * USDC)), 5 * USDC);
    assert_eq!(s.vaults.take(&s.ada, &id, &(5 * USDC)), 0);
    assert_eq!(s.vaults.open(&s.ada, &id), 0);
    assert_eq!(s.vaults.get(&s.ada, &id).total_saved, 105 * USDC);
    assert_eq!(s.token.balance(&s.ada), 1_000 * USDC);
    assert_eq!(
        s.vaults.try_ask_early(&s.ada, &s.vault(Rule::Flexible)),
        Err(Ok(Error::NotAllowed))
    );
}

#[test]
fn asking_early_waits_two_days() {
    for rule in [Rule::Wait, Rule::Emergency(25)] {
        let s = setup();
        let id = s.vault(rule);
        s.at(10 * DAY);
        assert_eq!(
            s.vaults.try_cancel_early(&s.ada, &id),
            Err(Ok(Error::NotAsked))
        );
        assert_eq!(s.vaults.ask_early(&s.ada, &id), START + 12 * DAY);
        assert_eq!(
            s.vaults.try_ask_early(&s.ada, &id),
            Err(Ok(Error::AlreadyAsked))
        );
        s.at(11 * DAY);
        s.vaults.cancel_early(&s.ada, &id);
        s.at(12 * DAY);
        assert_eq!(s.vaults.try_open(&s.ada, &id), Err(Ok(Error::StillShut)));
        assert_eq!(s.vaults.ask_early(&s.ada, &id), START + 14 * DAY);
        s.at(14 * DAY - 1);
        assert_eq!(s.vaults.try_open(&s.ada, &id), Err(Ok(Error::StillShut)));
        s.at(14 * DAY);
        assert_eq!(
            s.vaults.try_cancel_early(&s.ada, &id),
            Err(Ok(Error::AlreadyOpen))
        );
        assert_eq!(s.vaults.open(&s.ada, &id), 100 * USDC);

        // It never moves the date later.
        let id = s.vaults.create(&s.ada, &s.plan(rule, 1), &USDC);
        assert_eq!(s.vaults.ask_early(&s.ada, &id), START + 15 * DAY);
    }
}

#[test]
fn a_vault_with_a_wait_gives_no_part_of_its_money() {
    let s = setup();
    let id = s.vault(Rule::Wait);
    assert_eq!(s.vaults.can_take(&s.ada, &id), 0);
    assert_eq!(
        s.vaults.try_take(&s.ada, &id, &1),
        Err(Ok(Error::NotAllowed))
    );
}

#[test]
fn an_emergency_gives_its_share_once() {
    for percent in [10u32, 25, 50] {
        let s = setup();
        let id = s.vault(Rule::Emergency(percent));
        let most = i128::from(percent) * USDC;
        assert_eq!(s.vaults.can_take(&s.ada, &id), most);
        assert_eq!(
            s.vaults.try_take(&s.ada, &id, &(most + 1)),
            Err(Ok(Error::TooMuch))
        );
        // A refused attempt doesn't use it up. Taking less than the share does.
        assert_eq!(s.vaults.take(&s.ada, &id, &(5 * USDC)), 95 * USDC);
        assert_eq!(s.vaults.can_take(&s.ada, &id), 0);
        s.vaults.deposit(&s.ada, &id, &(100 * USDC));
        s.vaults.ask_early(&s.ada, &id);
        s.vaults.cancel_early(&s.ada, &id);
        assert_eq!(
            s.vaults.try_take(&s.ada, &id, &1),
            Err(Ok(Error::AlreadyTaken))
        );
        s.at(100 * DAY);
        assert_eq!(s.vaults.open(&s.ada, &id), 195 * USDC);
    }
}

#[test]
fn an_emergency_share_is_exact_and_never_rounds_up() {
    let s = setup();
    for (amount, percent, due) in [
        (1, 50, 0),
        (3, 50, 1),
        (99, 10, 9),
        (199, 25, 49),
        (12_345_678, 25, 3_086_419),
    ] {
        let plan = s.plan(Rule::Emergency(percent), 9);
        let id = s.vaults.create(&s.ada, &plan, &amount);
        assert_eq!(s.vaults.can_take(&s.ada, &id), due);
    }
}

#[test]
fn a_strict_vault_has_no_way_out() {
    let s = setup();
    let id = s.vault(Rule::Strict);
    for day in [0, 1, 50, 99] {
        s.at(day * DAY);
        assert_eq!(s.vaults.can_take(&s.ada, &id), 0);
        assert_eq!(
            s.vaults.try_take(&s.ada, &id, &1),
            Err(Ok(Error::NotAllowed))
        );
        assert_eq!(
            s.vaults.try_ask_early(&s.ada, &id),
            Err(Ok(Error::NotAllowed))
        );
        assert_eq!(
            s.vaults.try_cancel_early(&s.ada, &id),
            Err(Ok(Error::NotAsked))
        );
        assert_eq!(s.vaults.try_open(&s.ada, &id), Err(Ok(Error::StillShut)));
    }
    assert_eq!(s.held(), 100 * USDC);
}

#[test]
fn an_open_vault_takes_no_more_changes() {
    let s = setup();
    let id = s.vault(Rule::Emergency(50));
    s.vaults.set_accepting(&s.ada, &id, &true);
    s.at(100 * DAY);
    let e = Err(Ok(Error::AlreadyOpen));
    assert_eq!(s.vaults.try_deposit(&s.ada, &id, &1), e);
    assert_eq!(s.vaults.try_take(&s.ada, &id, &1), e);
    assert_eq!(s.vaults.try_contribute(&s.tobi, &s.ada, &id, &USDC), e);
    assert_eq!(s.vaults.can_take(&s.ada, &id), 0);
    assert!(s.vaults.try_ask_early(&s.ada, &id).is_err());
    assert!(s.vaults.try_set_accepting(&s.ada, &id, &false).is_err());
}

#[test]
fn others_add_money_only_while_the_owner_accepts_it() {
    let s = setup();
    let id = s.vault(Rule::Wait);
    let add = |amount: i128| s.vaults.try_contribute(&s.tobi, &s.ada, &id, &amount);
    let no = Err(Ok(Error::NotAccepting));
    assert_eq!(add(USDC), no);
    s.vaults.set_accepting(&s.ada, &id, &true);
    for bad in [i128::MIN, -1, 0, USDC - 1] {
        assert_eq!(add(bad), Err(Ok(Error::TooSmall)));
    }
    assert_eq!(add(USDC), Ok(Ok(101 * USDC)));

    // Not once the owner has asked to open early, and again after changing
    // their mind.
    s.vaults.ask_early(&s.ada, &id);
    assert_eq!(add(USDC), no);
    s.vaults.cancel_early(&s.ada, &id);
    assert_eq!(add(USDC), Ok(Ok(102 * USDC)));
    s.vaults.set_accepting(&s.ada, &id, &false);
    assert_eq!(add(USDC), no);

    // It all belongs to the owner.
    s.at(100 * DAY);
    assert_eq!(
        s.vaults.try_open(&s.tobi, &id),
        Err(Ok(Error::VaultNotFound))
    );
    assert_eq!(s.vaults.open(&s.ada, &id), 102 * USDC);
    assert_eq!(s.token.balance(&s.ada), 1_002 * USDC);
    assert_eq!(s.token.balance(&s.tobi), 998 * USDC);
}

#[test]
fn a_gift_becomes_the_recipients_vault() {
    for rule in [Rule::Wait, Rule::Strict] {
        let s = setup();
        s.vaults.create(&s.tobi, &s.plan(Rule::Wait, 5), &USDC);
        let gift = s.gift(rule);
        // Nothing appears among Tobi's vaults until he says yes.
        assert_eq!(s.vaults.count(&s.tobi), 1);
        s.at(DAY);
        let id = s.vaults.accept(&s.tobi, &s.ada, &gift);
        assert_eq!(id, 1);
        let v = s.vaults.get(&s.tobi, &id);
        assert_eq!(v.giver, Some(s.ada.clone()));
        assert_eq!(v.plan, s.vaults.get_gift(&s.ada, &gift).plan);
        assert!(v.balance == 50 * USDC && v.created_at == START + DAY && !v.accepting);

        // The giver has no power over it any more.
        let gone = Err(Ok(Error::GiftFinished));
        assert_eq!(s.vaults.try_take_back(&s.ada, &gift), gone);
        assert_eq!(
            s.vaults.try_accept(&s.tobi, &s.ada, &gift),
            Err(Ok(Error::GiftFinished))
        );
        s.at(100 * DAY);
        assert!(s.vaults.try_open(&s.ada, &id).is_err());
        assert_eq!(s.vaults.open(&s.tobi, &id), 50 * USDC);
        assert_eq!(s.token.balance(&s.tobi), 1_049 * USDC);
        assert_eq!(s.token.balance(&s.ada), 950 * USDC);
    }
}

#[test]
fn others_can_add_to_a_gift_only_after_it_is_accepted() {
    let s = setup();
    let gift = s.gift(Rule::Strict);
    assert_eq!(
        s.vaults.try_contribute(&s.ada, &s.tobi, &0, &USDC),
        Err(Ok(Error::VaultNotFound))
    );
    let id = s.vaults.accept(&s.tobi, &s.ada, &gift);
    s.vaults.set_accepting(&s.tobi, &id, &true);
    assert_eq!(s.vaults.contribute(&s.ada, &s.tobi, &id, &USDC), 51 * USDC);
}

#[test]
fn a_gift_can_be_taken_back_until_it_is_accepted() {
    let s = setup();
    let gift = s.gift(Rule::Strict);
    assert_eq!(s.held(), 50 * USDC);
    // Even long after the date.
    s.at(900 * DAY);
    assert_eq!(s.vaults.take_back(&s.ada, &gift), 50 * USDC);
    assert_eq!(s.token.balance(&s.ada), 1_000 * USDC);
    let gone = Err(Ok(Error::GiftFinished));
    assert_eq!(s.vaults.try_take_back(&s.ada, &gift), gone);
    assert_eq!(
        s.vaults.try_accept(&s.tobi, &s.ada, &gift),
        Err(Ok(Error::GiftFinished))
    );
    assert_eq!(s.vaults.get_gift(&s.ada, &gift).state, GiftState::TakenBack);
    assert_eq!(s.held(), 0);
}

#[test]
fn a_gift_accepted_after_its_date_opens_at_once() {
    let s = setup();
    let gift = s.gift(Rule::Strict);
    s.at(101 * DAY);
    let id = s.vaults.accept(&s.tobi, &s.ada, &gift);
    assert_eq!(s.vaults.open(&s.tobi, &id), 50 * USDC);
}

#[test]
fn gifts_go_only_to_the_person_named() {
    let s = setup();
    let gift = s.gift(Rule::Wait);
    let eve = Address::generate(&s.env);
    let wrong = Err(Ok(Error::WrongPerson));
    assert_eq!(s.vaults.try_accept(&eve, &s.ada, &gift), wrong);
    assert_eq!(s.vaults.try_accept(&s.ada, &s.ada, &gift), wrong);
    assert_eq!(
        s.vaults.try_accept(&s.tobi, &eve, &gift),
        Err(Ok(Error::GiftNotFound))
    );
    assert_eq!(
        s.vaults.try_take_back(&s.tobi, &gift),
        Err(Ok(Error::GiftNotFound))
    );
    let plan = s.plan(Rule::Wait, 9);
    for nobody in [s.ada.clone(), s.vaults.address.clone()] {
        assert_eq!(
            s.vaults.try_give(&s.ada, &nobody, &plan, &USDC),
            Err(Ok(Error::WrongPerson))
        );
    }
}

#[test]
fn refuses_bad_input() {
    let s = setup();
    let start = |plan: &Plan, amount: i128| s.vaults.try_create(&s.ada, plan, &amount);
    let good = s.plan(Rule::Wait, 9);
    for name in ["", "123456789012345678901234567890123"] {
        let plan = Plan {
            name: String::from_str(&s.env, name),
            ..good.clone()
        };
        assert_eq!(start(&plan, 1), Err(Ok(Error::InvalidName)));
    }
    for bad in [0, -1, i128::MIN] {
        assert_eq!(start(&good, bad), Err(Ok(Error::InvalidAmount)));
        let plan = Plan {
            target: bad,
            ..good.clone()
        };
        assert_eq!(start(&plan, 1), Err(Ok(Error::InvalidAmount)));
    }
    for percent in [0, 1, 11, 51, 100, u32::MAX] {
        assert_eq!(
            start(&s.plan(Rule::Emergency(percent), 9), 1),
            Err(Ok(Error::InvalidRule))
        );
    }
    for rule in RULES {
        let longest = if rule == Rule::Strict { 365 } else { 5 * 365 };
        let on = |open_at: u64| {
            let plan = Plan {
                open_at,
                ..s.plan(rule, 1)
            };
            start(&plan, 1)
        };
        for bad in [
            0,
            START - 1,
            START,
            START + longest * DAY + 1,
            START * 1000,
            u64::MAX,
        ] {
            assert_eq!(on(bad), Err(Ok(Error::InvalidOpenDate)));
        }
        assert!(on(START + 1).is_ok());
        assert!(on(START + longest * DAY).is_ok());
    }

    let give = |plan: &Plan, amount: i128| s.vaults.try_give(&s.ada, &s.tobi, plan, &amount);
    for rule in [Rule::Flexible, Rule::Emergency(10)] {
        assert_eq!(give(&s.plan(rule, 9), USDC), Err(Ok(Error::InvalidRule)));
    }
    assert_eq!(
        give(&s.plan(Rule::Strict, 366), USDC),
        Err(Ok(Error::InvalidOpenDate))
    );
    for bad in [i128::MIN, 0, USDC - 1] {
        assert_eq!(give(&good, bad), Err(Ok(Error::TooSmall)));
    }
    assert_eq!(s.vaults.count_gifts(&s.ada), 0);
}

#[test]
fn a_payment_that_fails_leaves_nothing_behind() {
    let s = setup();
    let too_much = 1_001 * USDC;
    let plan = s.plan(Rule::Wait, 9);
    assert!(s.vaults.try_create(&s.ada, &plan, &too_much).is_err());
    assert!(s
        .vaults
        .try_give(&s.ada, &s.tobi, &plan, &too_much)
        .is_err());
    assert_eq!(s.vaults.count(&s.ada) + s.vaults.count_gifts(&s.ada), 0);
    let id = s.vault(Rule::Wait);
    s.vaults.set_accepting(&s.ada, &id, &true);
    assert!(s.vaults.try_deposit(&s.ada, &id, &too_much).is_err());
    assert!(s
        .vaults
        .try_contribute(&s.tobi, &s.ada, &id, &too_much)
        .is_err());
    assert!(s.vaults.try_deposit(&s.ada, &id, &i128::MAX).is_err());
    assert_eq!(s.vaults.get(&s.ada, &id).balance, 100 * USDC);
    assert_eq!(s.held(), 100 * USDC);
}

#[test]
fn every_change_needs_the_right_signature() {
    let s = setup();
    let id = s.vault(Rule::Flexible);
    let wait = s.vault(Rule::Wait);
    s.vaults.set_accepting(&s.ada, &id, &true);
    let gift = s.gift(Rule::Wait);
    let plan = s.plan(Rule::Wait, 9);

    // Signing nothing.
    let none = s.vaults.mock_auths(&[]);
    assert!(none.try_create(&s.ada, &plan, &1).is_err());
    assert!(none.try_deposit(&s.ada, &id, &1).is_err());
    assert!(none.try_contribute(&s.tobi, &s.ada, &id, &USDC).is_err());
    assert!(none.try_set_accepting(&s.ada, &id, &false).is_err());
    assert!(none.try_take(&s.ada, &id, &1).is_err());
    assert!(none.try_ask_early(&s.ada, &wait).is_err());
    assert!(none.try_cancel_early(&s.ada, &wait).is_err());
    assert!(none.try_open(&s.ada, &id).is_err());
    assert!(none.try_give(&s.ada, &s.tobi, &plan, &USDC).is_err());
    assert!(none.try_accept(&s.tobi, &s.ada, &gift).is_err());
    assert!(none.try_take_back(&s.ada, &gift).is_err());

    // Signing as yourself for someone else.
    let eve = Address::generate(&s.env);
    let as_eve = |fn_name: &'static str, args: soroban_sdk::Vec<soroban_sdk::Val>| {
        s.env.mock_auths(&[MockAuth {
            address: &eve,
            invoke: &MockAuthInvoke {
                contract: &s.vaults.address,
                fn_name,
                args,
                sub_invokes: &[],
            },
        }]);
    };
    as_eve("take", (s.ada.clone(), id, USDC).into_val(&s.env));
    assert!(s.vaults.try_take(&s.ada, &id, &USDC).is_err());
    as_eve("open", (s.ada.clone(), id).into_val(&s.env));
    assert!(s.vaults.try_open(&s.ada, &id).is_err());
    as_eve(
        "accept",
        (s.tobi.clone(), s.ada.clone(), gift).into_val(&s.env),
    );
    assert!(s.vaults.try_accept(&s.tobi, &s.ada, &gift).is_err());
    as_eve("take_back", (s.ada.clone(), gift).into_val(&s.env));
    assert!(s.vaults.try_take_back(&s.ada, &gift).is_err());
    assert_eq!(s.held(), 250 * USDC);
}

#[test]
fn lists_in_pages() {
    let s = setup();
    for _ in 0..23 {
        s.vaults.create(&s.ada, &s.plan(Rule::Wait, 9), &1);
        s.vaults
            .give(&s.ada, &s.tobi, &s.plan(Rule::Wait, 9), &USDC);
    }
    assert_eq!(s.vaults.list(&s.ada, &0, &99).len(), 20);
    assert_eq!(s.vaults.list(&s.ada, &20, &20).len(), 3);
    assert_eq!(s.vaults.list(&s.ada, &u32::MAX, &u32::MAX).len(), 0);
    assert_eq!(s.vaults.list_gifts(&s.ada, &0, &99).len(), 20);
    let last = s.vaults.list_gifts(&s.ada, &22, &20);
    assert_eq!((last.len(), last.get_unchecked(0).id), (1, 22));
    assert_eq!(s.vaults.list_gifts(&s.tobi, &0, &20).len(), 0);
}

#[test]
fn settings_are_fixed_at_deployment() {
    let s = setup();
    assert_eq!(s.vaults.token(), s.token.address);
    assert_eq!(s.vaults.early_wait(), 2 * DAY);
    assert_eq!(s.vaults.minimum(), USDC);
}

#[test]
#[should_panic(expected = "Error(Contract, #11)")]
fn deployment_refuses_no_wait() {
    let env = Env::default();
    env.register(VaultsContract, (Address::generate(&env), 0u64, 1i128));
}

#[test]
#[should_panic(expected = "Error(Contract, #11)")]
fn deployment_refuses_a_wait_over_30_days() {
    let env = Env::default();
    env.register(
        VaultsContract,
        (Address::generate(&env), 30 * DAY + 1, 1i128),
    );
}

#[test]
#[should_panic(expected = "Error(Contract, #2)")]
fn deployment_refuses_no_minimum() {
    let env = Env::default();
    env.register(VaultsContract, (Address::generate(&env), DAY, 0i128));
}

#[test]
fn records_are_kept_alive() {
    let s = setup();
    let id = s.vault(Rule::Strict);
    let gift = s.gift(Rule::Strict);
    let keys = [
        DataKey::Vault(s.ada.clone(), id),
        DataKey::Gift(s.ada.clone(), gift),
    ];
    let ttl = |key: &DataKey| {
        s.env.as_contract(&s.vaults.address, || {
            s.env.storage().persistent().get_ttl(key)
        })
    };
    let full = ttl(&keys[0]);
    s.env
        .ledger()
        .with_mut(|l| l.sequence_number += full * 3 / 4);
    assert!(ttl(&keys[0]) < full / 2 && ttl(&keys[1]) < full / 2);
    let anyone = s.vaults.mock_auths(&[]);
    anyone.keep_alive(&s.ada, &id);
    anyone.keep_gift_alive(&s.ada, &gift);
    assert!(ttl(&keys[0]) == full && ttl(&keys[1]) == full);
    assert!(s.vaults.try_keep_alive(&s.ada, &7).is_err());
    assert!(s.vaults.try_keep_gift_alive(&s.ada, &7).is_err());
}

#[test]
fn every_change_is_announced() {
    let s = setup();
    let seen = |expected: usize| {
        let events = s.env.events().all().filter_by_contract(&s.vaults.address);
        assert_eq!(events.events().len(), expected);
    };
    let id = s.vault(Rule::Emergency(50));
    seen(2);
    s.vaults.deposit(&s.ada, &id, &1);
    seen(1);
    s.vaults.set_accepting(&s.ada, &id, &true);
    seen(1);
    s.vaults.contribute(&s.tobi, &s.ada, &id, &USDC);
    seen(1);
    s.vaults.take(&s.ada, &id, &1);
    seen(1);
    s.vaults.ask_early(&s.ada, &id);
    seen(1);
    s.vaults.cancel_early(&s.ada, &id);
    seen(1);
    let gift = s.gift(Rule::Wait);
    seen(1);
    s.vaults.accept(&s.tobi, &s.ada, &gift);
    seen(3);
    let gift = s.gift(Rule::Wait);
    s.vaults.take_back(&s.ada, &gift);
    seen(1);
    s.at(100 * DAY);
    s.vaults.open(&s.ada, &id);
    seen(1);
}

/// Thousands of random actions by three people, with the rules written out a
/// second time here. After each one, money may only have moved the way the
/// rules say, and every cent must be accounted for.
#[test]
fn money_always_adds_up() {
    let mut moved = [0u32; 5];
    for seed in 1..=16u64 {
        let s = setup();
        s.env.cost_estimate().budget().reset_unlimited();
        let mut r = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut rand = move |n: u64| {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            r % n
        };
        let people = [s.ada.clone(), s.tobi.clone(), Address::generate(&s.env)];
        StellarAssetClient::new(&s.env, &s.token.address).mint(&people[2], &(1_000 * USDC));
        let mut now = 0u64;
        for _ in 0..300 {
            now += rand(DAY);
            s.at(now);
            let time = START + now;
            let p = &people[rand(3) as usize];
            let q = &people[rand(3) as usize];
            // Mostly recent ones, which are more often still shut, and now and
            // then one that doesn't exist.
            let id = s.vaults.count(p).saturating_sub(rand(5) as u32);
            let gift = s.vaults.count_gifts(q).saturating_sub(rand(4) as u32);
            let before = s.vaults.try_get(p, &id).ok().map(|v| v.unwrap());
            let present = s.vaults.try_get_gift(q, &gift).ok().map(|g| g.unwrap());
            let amount = (rand(12) as i128 - 1) * USDC + rand(7) as i128;
            let mut plan = s.plan(RULES[rand(6) as usize], 1);
            plan.open_at = time + 1 + rand(40 * DAY);
            let wallets = people.clone().map(|x| s.token.balance(&x));
            let shut = |v: &Vault| {
                !v.closed && time < v.plan.open_at && v.early_at.is_none_or(|e| time < e)
            };
            // Who should be paid, and how much. Everyone else must not be.
            let mut paid: Option<(&Address, i128)> = None;
            let mut may_pay_in: Option<&Address> = None;
            match rand(17) {
                0 | 1 => {
                    may_pay_in = Some(p);
                    let _ = s.vaults.try_create(p, &plan, &amount);
                }
                2 => {
                    may_pay_in = Some(p);
                    let _ = s.vaults.try_deposit(p, &id, &amount);
                }
                3 | 10 => {
                    may_pay_in = Some(q);
                    let ok = s.vaults.try_contribute(q, p, &id, &amount).is_ok();
                    if ok {
                        let v = before.as_ref().unwrap();
                        assert!(shut(v) && v.accepting && v.early_at.is_none() && amount >= USDC);
                        moved[0] += 1;
                    }
                }
                4 | 11 => {
                    let _ = s.vaults.try_set_accepting(p, &id, &(rand(4) > 0));
                }
                5 | 12 => {
                    let ok = matches!(s.vaults.try_take(p, &id, &amount), Ok(Ok(_)));
                    let due = before.as_ref().is_some_and(|v| {
                        let most = match v.plan.rule {
                            Rule::Flexible => v.balance,
                            Rule::Emergency(n) if !v.share_used => v.balance * i128::from(n) / 100,
                            _ => 0,
                        };
                        shut(v) && amount > 0 && amount <= most
                    });
                    assert_eq!(ok, due);
                    if ok {
                        paid = Some((p, amount));
                        moved[1] += 1;
                    }
                }
                6 => {
                    let _ = if rand(3) > 0 {
                        s.vaults.try_ask_early(p, &id).is_ok()
                    } else {
                        s.vaults.try_cancel_early(p, &id).is_ok()
                    };
                }
                7 => {
                    let ok = matches!(s.vaults.try_open(p, &id), Ok(Ok(_)));
                    let due = before
                        .as_ref()
                        .is_some_and(|v| !v.closed && (v.plan.rule == Rule::Flexible || !shut(v)));
                    assert_eq!(ok, due);
                    if ok {
                        paid = Some((p, before.as_ref().unwrap().balance));
                        moved[2] += 1;
                    }
                }
                8 | 13 => {
                    may_pay_in = Some(q);
                    let _ = s.vaults.try_give(q, p, &plan, &amount);
                }
                _ => {
                    let waits = present
                        .as_ref()
                        .filter(|g| g.state == GiftState::Waiting)
                        .cloned();
                    if rand(3) > 0 {
                        let ok = matches!(s.vaults.try_accept(p, q, &gift), Ok(Ok(_)));
                        assert_eq!(ok, waits.is_some_and(|g| g.recipient == *p));
                        moved[3] += u32::from(ok);
                    } else {
                        let ok = matches!(s.vaults.try_take_back(q, &gift), Ok(Ok(_)));
                        assert_eq!(ok, waits.is_some());
                        if ok {
                            paid = Some((q, waits.unwrap().amount));
                            moved[4] += 1;
                        }
                    }
                }
            }
            for (x, had) in people.iter().zip(wallets) {
                let change = s.token.balance(x) - had;
                match paid {
                    Some((who, due)) if who == x => assert_eq!(change, due),
                    _ if may_pay_in == Some(x) => assert!(change <= 0),
                    _ => assert_eq!(change, 0),
                }
            }
            let mut sum = 0;
            for x in &people {
                for from in (0..s.vaults.count(x)).step_by(20) {
                    for v in s.vaults.list(x, &from, &20).iter() {
                        assert!(v.balance >= 0 && v.total_saved >= v.balance);
                        sum += v.balance;
                    }
                }
                for from in (0..s.vaults.count_gifts(x)).step_by(20) {
                    for g in s.vaults.list_gifts(x, &from, &20).iter() {
                        if g.state == GiftState::Waiting {
                            sum += g.amount;
                        }
                    }
                }
            }
            assert_eq!(s.held(), sum);
            let wallets: i128 = people.iter().map(|x| s.token.balance(x)).sum();
            assert_eq!(wallets + sum, 3_000 * USDC);
        }
    }
    // The run must really have tried each way that money moves.
    assert!(moved.iter().all(|n| *n >= 20), "{moved:?}");
}

#[test]
fn cancelling_at_the_last_second_restores_maturity_and_pays_once() {
    let s = setup();
    let id = s.vault(Rule::Wait);
    s.vaults.deposit(&s.ada, &id, &(2 * USDC));
    assert_eq!(s.vaults.ask_early(&s.ada, &id), START + 2 * DAY);
    s.at(2 * DAY - 1);
    s.vaults.cancel_early(&s.ada, &id);
    s.at(2 * DAY);
    assert_eq!(s.vaults.try_open(&s.ada, &id), Err(Ok(Error::StillShut)));
    assert_eq!(s.held(), 102 * USDC);
    s.at(99 * DAY);
    assert_eq!(s.vaults.ask_early(&s.ada, &id), START + 100 * DAY);
    s.at(100 * DAY - 1);
    assert_eq!(s.vaults.try_open(&s.ada, &id), Err(Ok(Error::StillShut)));
    s.at(100 * DAY);
    assert_eq!(s.vaults.open(&s.ada, &id), 102 * USDC);
    assert_eq!(s.vaults.try_open(&s.ada, &id), Err(Ok(Error::Closed)));
    assert_eq!(s.token.balance(&s.ada), 1_000 * USDC);
    assert_eq!(s.held(), 0);
}

const UNTIL: u32 = 3_000;

impl Setup<'_> {
    /// $1 a day, ten times.
    fn auto(&self, id: u32) {
        self.vaults
            .start_auto(&self.ada, &id, &USDC, &DAY, &10, &UNTIL);
    }
    fn allowed(&self) -> i128 {
        self.token.allowance(&self.ada, &self.vaults.address)
    }
}

#[test]
fn auto_saves_once_a_day_and_no_more() {
    let s = setup();
    let id = s.vault(Rule::Wait);
    s.auto(id);
    assert_eq!(s.allowed(), 10 * USDC);
    assert_eq!(s.vaults.run_auto(&s.ada, &id), 101 * USDC);
    assert_eq!(s.vaults.try_run_auto(&s.ada, &id), Err(Ok(Error::TooSoon)));
    s.at(DAY - 1);
    assert_eq!(s.vaults.try_run_auto(&s.ada, &id), Err(Ok(Error::TooSoon)));
    s.at(DAY);
    assert_eq!(s.vaults.run_auto(&s.ada, &id), 102 * USDC);
    // Missed days are not caught up.
    s.at(5 * DAY);
    assert_eq!(s.vaults.run_auto(&s.ada, &id), 103 * USDC);
    assert_eq!(s.vaults.try_run_auto(&s.ada, &id), Err(Ok(Error::TooSoon)));
    assert_eq!(s.allowed(), 7 * USDC);
    assert_eq!(s.held(), 103 * USDC);
}

#[test]
fn auto_ends_after_the_last_time() {
    let s = setup();
    let id = s.vault(Rule::Strict);
    s.vaults.start_auto(&s.ada, &id, &USDC, &DAY, &2, &UNTIL);
    s.vaults.run_auto(&s.ada, &id);
    s.at(DAY);
    s.vaults.run_auto(&s.ada, &id);
    assert_eq!(s.vaults.get_auto(&s.ada, &id), None);
    assert_eq!(s.allowed(), 0);
    s.at(2 * DAY);
    assert_eq!(
        s.vaults.try_run_auto(&s.ada, &id),
        Err(Ok(Error::NoAutoSave))
    );
}

#[test]
fn auto_waits_while_an_early_opening_is_asked_for() {
    let s = setup();
    let id = s.vault(Rule::Wait);
    s.auto(id);
    s.vaults.ask_early(&s.ada, &id);
    assert_eq!(
        s.vaults.try_run_auto(&s.ada, &id),
        Err(Ok(Error::NotAllowed))
    );
    s.vaults.cancel_early(&s.ada, &id);
    assert_eq!(s.vaults.run_auto(&s.ada, &id), 101 * USDC);
}

#[test]
fn stopping_auto_keeps_other_vaults_allowance() {
    let s = setup();
    let (a, b) = (s.vault(Rule::Wait), s.vault(Rule::Wait));
    s.auto(a);
    s.auto(b);
    assert_eq!(s.allowed(), 20 * USDC);
    // Starting again replaces, it doesn't add.
    s.auto(a);
    assert_eq!(s.allowed(), 20 * USDC);
    s.vaults.stop_auto(&s.ada, &a, &UNTIL);
    assert_eq!(s.allowed(), 10 * USDC);
    assert_eq!(
        s.vaults.try_run_auto(&s.ada, &a),
        Err(Ok(Error::NoAutoSave))
    );
    assert_eq!(s.vaults.run_auto(&s.ada, &b), 101 * USDC);
    assert_eq!(
        s.vaults.try_stop_auto(&s.ada, &a, &UNTIL),
        Err(Ok(Error::NoAutoSave))
    );
}

#[test]
fn auto_refuses_bad_schedules_and_shut_out_vaults() {
    let s = setup();
    let id = s.vault(Rule::Wait);
    for (amount, every, times, error) in [
        (0, DAY, 10, Error::InvalidAmount),
        (USDC, DAY - 1, 10, Error::BadSchedule),
        (USDC, DAY, 0, Error::BadSchedule),
        (USDC, DAY, 181, Error::BadSchedule),
    ] {
        assert_eq!(
            s.vaults
                .try_start_auto(&s.ada, &id, &amount, &every, &times, &UNTIL),
            Err(Ok(error))
        );
    }
    s.auto(id);
    s.at(100 * DAY);
    assert_eq!(
        s.vaults.try_run_auto(&s.ada, &id),
        Err(Ok(Error::AlreadyOpen))
    );
}

#[test]
fn auto_moves_nothing_without_the_owners_approval() {
    let s = setup();
    let id = s.vault(Rule::Wait);
    s.auto(id);
    s.env.set_auths(&[]);
    // Anyone can run what is due, but only the owner can set or stop it.
    assert_eq!(s.vaults.run_auto(&s.ada, &id), 101 * USDC);
    assert!(s
        .vaults
        .try_start_auto(&s.ada, &id, &(50 * USDC), &DAY, &1, &UNTIL)
        .is_err());
    assert!(s.vaults.try_stop_auto(&s.ada, &id, &UNTIL).is_err());
}
