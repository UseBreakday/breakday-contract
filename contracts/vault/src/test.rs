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

struct Setup<'a> {
    env: Env,
    vaults: VaultContractClient<'a>,
    token: TokenClient<'a>,
    ada: Address,
}

fn setup<'a>() -> Setup<'a> {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(START);
    let issuer = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(issuer);
    let id = env.register(VaultContract, (sac.address(), 2 * DAY));
    let ada = Address::generate(&env);
    StellarAssetClient::new(&env, &sac.address()).mint(&ada, &(1_000 * USDC));
    Setup {
        vaults: VaultContractClient::new(&env, &id),
        token: TokenClient::new(&env, &sac.address()),
        ada,
        env,
    }
}

impl Setup<'_> {
    fn name(&self) -> String {
        String::from_str(&self.env, "Rent")
    }
    fn rent(&self) -> u32 {
        self.vaults.create(
            &self.ada,
            &self.name(),
            &0,
            &(900 * USDC),
            &(START + 100 * DAY),
            &(25 * USDC),
        )
    }
    fn at(&self, seconds: u64) {
        self.env.ledger().set_timestamp(START + seconds);
    }
    fn held(&self) -> i128 {
        self.token.balance(&self.vaults.address)
    }
}

#[test]
fn saves_and_opens_on_the_day() {
    let s = setup();
    let id = s.rent();
    assert_eq!(s.vaults.deposit(&s.ada, &id, &(75 * USDC)), 100 * USDC);
    assert_eq!(s.held(), 100 * USDC);

    s.at(100 * DAY - 1);
    assert_eq!(s.vaults.try_open(&s.ada, &id), Err(Ok(Error::StillShut)));
    assert!(!s.vaults.is_open(&s.ada, &id));

    s.at(100 * DAY);
    assert!(s.vaults.is_open(&s.ada, &id));
    assert_eq!(s.vaults.open(&s.ada, &id), 100 * USDC);
    assert_eq!(s.token.balance(&s.ada), 1_000 * USDC);
    assert_eq!(s.held(), 0);

    let v = s.vaults.get(&s.ada, &id);
    assert!(v.closed && v.balance == 0 && v.total_saved == 100 * USDC);
    assert!(!s.vaults.is_open(&s.ada, &id));
}

#[test]
fn a_finished_vault_stays_finished() {
    let s = setup();
    let id = s.rent();
    s.at(100 * DAY);
    s.vaults.open(&s.ada, &id);
    assert_eq!(s.vaults.try_open(&s.ada, &id), Err(Ok(Error::Closed)));
    assert_eq!(
        s.vaults.try_deposit(&s.ada, &id, &1),
        Err(Ok(Error::Closed))
    );
    assert_eq!(s.vaults.try_ask_early(&s.ada, &id), Err(Ok(Error::Closed)));
    assert_eq!(
        s.vaults.try_cancel_early(&s.ada, &id),
        Err(Ok(Error::Closed))
    );
}

#[test]
fn early_opening_waits_two_days() {
    let s = setup();
    let id = s.rent();
    s.at(10 * DAY);
    assert_eq!(s.vaults.ask_early(&s.ada, &id), START + 12 * DAY);
    assert_eq!(
        s.vaults.try_ask_early(&s.ada, &id),
        Err(Ok(Error::AlreadyAsked))
    );
    s.at(12 * DAY - 1);
    assert_eq!(s.vaults.try_open(&s.ada, &id), Err(Ok(Error::StillShut)));
    s.at(12 * DAY);
    assert_eq!(s.vaults.open(&s.ada, &id), 25 * USDC);
}

#[test]
fn cancelling_shuts_it_until_the_date_and_restarts_the_wait() {
    let s = setup();
    let id = s.rent();
    s.vaults.ask_early(&s.ada, &id);
    s.at(DAY);
    s.vaults.cancel_early(&s.ada, &id);
    assert_eq!(
        s.vaults.try_cancel_early(&s.ada, &id),
        Err(Ok(Error::NotAsked))
    );
    s.at(50 * DAY);
    assert_eq!(s.vaults.try_open(&s.ada, &id), Err(Ok(Error::StillShut)));
    assert_eq!(s.vaults.ask_early(&s.ada, &id), START + 52 * DAY);
}

#[test]
fn asking_early_never_moves_the_date_later() {
    let s = setup();
    let id = s.rent();
    s.at(99 * DAY);
    assert_eq!(s.vaults.ask_early(&s.ada, &id), START + 100 * DAY);
}

#[test]
fn an_open_vault_takes_no_more_changes() {
    let s = setup();
    let id = s.rent();
    s.at(100 * DAY);
    assert_eq!(
        s.vaults.try_deposit(&s.ada, &id, &1),
        Err(Ok(Error::AlreadyOpen))
    );
    assert_eq!(
        s.vaults.try_ask_early(&s.ada, &id),
        Err(Ok(Error::AlreadyOpen))
    );
    assert_eq!(
        s.vaults.try_cancel_early(&s.ada, &id),
        Err(Ok(Error::AlreadyOpen))
    );
}

#[test]
fn refuses_bad_input() {
    let s = setup();
    let make = |name: &str, target: i128, open_at: u64, first: i128| {
        s.vaults
            .try_create(
                &s.ada,
                &String::from_str(&s.env, name),
                &0,
                &target,
                &open_at,
                &first,
            )
            .map(|r| r.unwrap())
            .map_err(|e| e.unwrap())
    };
    let ok = START + DAY;
    assert_eq!(make("", 1, ok, 1), Err(Error::InvalidName));
    assert_eq!(make(&"x".repeat(33), 1, ok, 1), Err(Error::InvalidName));
    assert_eq!(make("Rent", 0, ok, 1), Err(Error::InvalidAmount));
    assert_eq!(make("Rent", 1, ok, 0), Err(Error::InvalidAmount));
    assert_eq!(make("Rent", 1, ok, -1), Err(Error::InvalidAmount));
    assert_eq!(make("Rent", 1, START, 1), Err(Error::InvalidOpenDate));
    assert_eq!(
        make("Rent", 1, START + MAX_LOCK_SECONDS + 1, 1),
        Err(Error::InvalidOpenDate)
    );
    assert_eq!(make("Rent", 1, ok * 1000, 1), Err(Error::InvalidOpenDate));
    assert_eq!(s.vaults.count(&s.ada), 0);
    assert_eq!(make(&"x".repeat(32), 1, START + MAX_LOCK_SECONDS, 1), Ok(0));
    assert_eq!(
        s.vaults.try_deposit(&s.ada, &0, &0),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(
        s.vaults.try_deposit(&s.ada, &0, &-5),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(
        s.vaults.try_deposit(&s.ada, &9, &1),
        Err(Ok(Error::VaultNotFound))
    );
    assert_eq!(s.vaults.try_open(&s.ada, &9), Err(Ok(Error::VaultNotFound)));
}

#[test]
fn a_payment_that_fails_leaves_nothing_behind() {
    let s = setup();
    let too_much = 1_001 * USDC;
    assert!(s
        .vaults
        .try_create(&s.ada, &s.name(), &0, &too_much, &(START + DAY), &too_much)
        .is_err());
    assert_eq!(s.vaults.count(&s.ada), 0);
    let id = s.rent();
    assert!(s.vaults.try_deposit(&s.ada, &id, &too_much).is_err());
    assert_eq!(s.vaults.get(&s.ada, &id).balance, 25 * USDC);
    assert_eq!(s.held(), 25 * USDC);
}

#[test]
fn nobody_else_can_act_on_a_vault() {
    let s = setup();
    let id = s.rent();
    s.at(100 * DAY);
    let thief = Address::generate(&s.env);

    // Signing as yourself for someone else's vault is not enough.
    let args = (s.ada.clone(), id).into_val(&s.env);
    let as_thief = [MockAuth {
        address: &thief,
        invoke: &MockAuthInvoke {
            contract: &s.vaults.address,
            fn_name: "open",
            args,
            sub_invokes: &[],
        },
    }];
    assert!(s
        .vaults
        .mock_auths(&as_thief)
        .try_open(&s.ada, &id)
        .is_err());

    // Neither is signing nothing, for every call that changes a vault.
    let none = s.vaults.mock_auths(&[]);
    assert!(none.try_open(&s.ada, &id).is_err());
    s.at(DAY);
    assert!(none.try_deposit(&s.ada, &id, &1).is_err());
    assert!(none.try_ask_early(&s.ada, &id).is_err());
    assert!(none.try_cancel_early(&s.ada, &id).is_err());
    assert!(none
        .try_create(&s.ada, &s.name(), &0, &1, &(START + 9 * DAY), &1)
        .is_err());

    // The thief has no vault of their own to open.
    s.env.mock_all_auths();
    assert_eq!(
        s.vaults.try_open(&thief, &id),
        Err(Ok(Error::VaultNotFound))
    );
    assert_eq!(s.held(), 25 * USDC);
}

#[test]
fn opening_one_vault_leaves_the_others_alone() {
    let s = setup();
    let bola = Address::generate(&s.env);
    StellarAssetClient::new(&s.env, &s.token.address).mint(&bola, &(50 * USDC));
    let first = s.rent();
    let second = s.rent();
    s.vaults.create(
        &bola,
        &s.name(),
        &1,
        &USDC,
        &(START + 5 * DAY),
        &(50 * USDC),
    );
    s.at(5 * DAY);
    assert_eq!(s.vaults.open(&bola, &0), 50 * USDC);
    assert_eq!((first, second), (0, 1));
    assert_eq!(s.vaults.get(&s.ada, &first).balance, 25 * USDC);
    assert_eq!(s.vaults.get(&s.ada, &second).balance, 25 * USDC);
    assert_eq!(s.held(), 50 * USDC);
}

#[test]
fn lists_in_pages() {
    let s = setup();
    for _ in 0..23 {
        s.vaults
            .create(&s.ada, &s.name(), &0, &1, &(START + DAY), &1);
    }
    assert_eq!(s.vaults.count(&s.ada), 23);
    assert_eq!(s.vaults.list(&s.ada, &0, &1_000).len(), MAX_PAGE);
    let rest = s.vaults.list(&s.ada, &20, &20);
    assert_eq!((rest.len(), rest.get(0).unwrap().id), (3, 20));
    assert_eq!(s.vaults.list(&s.ada, &u32::MAX, &u32::MAX).len(), 0);
    assert_eq!(s.vaults.list(&Address::generate(&s.env), &0, &20).len(), 0);
}

#[test]
fn settings_are_fixed_at_deployment() {
    let s = setup();
    assert_eq!(s.vaults.token(), s.token.address);
    assert_eq!(s.vaults.early_wait(), 2 * DAY);
}

#[test]
#[should_panic(expected = "Error(Contract, #11)")]
fn deployment_refuses_no_wait() {
    let env = Env::default();
    env.register(VaultContract, (Address::generate(&env), 0u64));
}

#[test]
#[should_panic(expected = "Error(Contract, #11)")]
fn deployment_refuses_a_wait_over_30_days() {
    let env = Env::default();
    env.register(
        VaultContract,
        (Address::generate(&env), MAX_EARLY_WAIT_SECONDS + 1),
    );
}

#[test]
fn records_are_kept_alive() {
    let s = setup();
    let id = s.rent();
    let key = DataKey::Vault(s.ada.clone(), id);
    let ttl = || {
        s.env.as_contract(&s.vaults.address, || {
            s.env.storage().persistent().get_ttl(&key)
        })
    };
    let full = ttl();
    s.env
        .ledger()
        .with_mut(|l| l.sequence_number += full * 3 / 4);
    assert!(ttl() < full / 2);
    s.vaults.mock_auths(&[]).keep_alive(&s.ada, &id);
    assert_eq!(ttl(), full);
    assert_eq!(
        s.vaults.try_keep_alive(&s.ada, &7),
        Err(Ok(Error::VaultNotFound))
    );
}

#[test]
fn every_change_is_announced() {
    let s = setup();
    let seen = || {
        s.env
            .events()
            .all()
            .filter_by_contract(&s.vaults.address)
            .events()
            .len()
    };
    let id = s.rent();
    assert_eq!(seen(), 2);
    s.vaults.deposit(&s.ada, &id, &1);
    assert_eq!(seen(), 1);
    s.vaults.ask_early(&s.ada, &id);
    assert_eq!(seen(), 1);
    s.vaults.cancel_early(&s.ada, &id);
    assert_eq!(seen(), 1);
    s.at(100 * DAY);
    s.vaults.open(&s.ada, &id);
    assert_eq!(seen(), 1);
}

/// Runs thousands of random actions by three savers against a simple model and
/// checks after each one that no money appears, vanishes or leaves early.
#[test]
fn money_always_adds_up() {
    for seed in 1..=12u64 {
        let s = setup();
        s.env.cost_estimate().budget().reset_unlimited();
        let mut r = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut rand = move |n: u64| {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            r % n
        };
        let people = [
            s.ada.clone(),
            Address::generate(&s.env),
            Address::generate(&s.env),
        ];
        let mint = StellarAssetClient::new(&s.env, &s.token.address);
        mint.mint(&people[1], &(1_000 * USDC));
        mint.mint(&people[2], &(1_000 * USDC));
        let mut now = 0u64;
        for _ in 0..250 {
            now += rand(3 * DAY);
            s.at(now);
            let p = &people[rand(3) as usize];
            let n = s.vaults.count(p);
            let id = rand(u64::from(n) + 1) as u32;
            let before = s.vaults.try_get(p, &id).ok().map(|v| v.unwrap());
            let time = START + now;
            match rand(6) {
                0 => {
                    let open_at = time + 1 + rand(40 * DAY);
                    let _ = s.vaults.try_create(
                        p,
                        &s.name(),
                        &0,
                        &USDC,
                        &open_at,
                        &(rand(20) as i128 * USDC),
                    );
                }
                1 | 2 => {
                    let _ = s.vaults.try_deposit(p, &id, &(rand(30) as i128 * USDC));
                }
                3 => {
                    let _ = s.vaults.try_ask_early(p, &id);
                }
                4 => {
                    let _ = s.vaults.try_cancel_early(p, &id);
                }
                _ => {
                    let wallet = s.token.balance(p);
                    let result = s.vaults.try_open(p, &id);
                    let due = before.as_ref().is_some_and(|v| {
                        !v.closed && (time >= v.open_at || v.early_at.is_some_and(|e| time >= e))
                    });
                    assert_eq!(matches!(result, Ok(Ok(_))), due);
                    let paid = if due { before.unwrap().balance } else { 0 };
                    assert_eq!(s.token.balance(p) - wallet, paid);
                }
            }
            let mut sum = 0;
            for q in &people {
                for start in (0..s.vaults.count(q)).step_by(20) {
                    sum += s
                        .vaults
                        .list(q, &start, &20)
                        .iter()
                        .map(|v| v.balance)
                        .sum::<i128>();
                }
            }
            assert_eq!(s.held(), sum);
            let wallets: i128 = people.iter().map(|q| s.token.balance(q)).sum();
            assert_eq!(wallets + sum, 3_000 * USDC);
        }
    }
}
