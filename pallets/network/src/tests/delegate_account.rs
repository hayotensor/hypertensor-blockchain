use super::mock::*;
use crate::tests::test_utils::*;
use crate::Event;
use crate::{
    ColdkeyValidatorId, DelegateAccount, DelegateAccountStake, Error, MaxAttestationSubnetNodes,
    MaxSubnets, MinActiveNodeStakeEpochs, MinSubnetMinStake, OverwatchMinStakeBalance,
    OverwatchNodeIdHotkey, OverwatchNodes, PeerInfo, StakeCooldownEpochs, StakeUnbondingLedger,
    SubnetName, SubnetNodeClass, SubnetState, TotalAccountDelegateStake, TotalActiveSubnets,
    TotalSubnetNodes, TotalValidatorIds, ValidatorsData,
};
use frame_support::traits::Currency;
use frame_support::{assert_err, assert_ok};
use sp_runtime::ArithmeticError;
use sp_std::collections::btree_map::BTreeMap;

#[test]
fn test_update_delegate_account() {
    new_test_ext().execute_with(|| {
        let coldkey = account(0);
        let hotkey = account(1);
        let reward_rate = test_percent(1, 20); // 5%
        fund_validator_registration(&coldkey);
        assert_ok!(Network::do_register_validator(
            RuntimeOrigin::signed(coldkey.clone()),
            hotkey,
            reward_rate,
            None,
            None,
        ));

        let current_id = TotalValidatorIds::<Test>::get();

        let new_delegate_account_id = account(100);
        let delegate_rate = test_percent(2, 5);
        assert_ok!(Network::update_validator_delegate_account(
            RuntimeOrigin::signed(coldkey.clone()),
            current_id,
            Some(new_delegate_account_id.clone()),
            Some(delegate_rate),
        ));

        let data = ValidatorsData::<Test>::get(current_id);
        assert_eq!(
            data.delegate_account.clone().unwrap().account_id,
            new_delegate_account_id
        );
        assert_eq!(data.delegate_account.clone().unwrap().rate, delegate_rate);
    })
}

#[test]
fn test_update_delegate_account_not_key_owner_error() {
    new_test_ext().execute_with(|| {
        let coldkey = account(0);
        let hotkey = account(1);
        let reward_rate = test_percent(1, 20); // 5%
        fund_validator_registration(&coldkey);
        assert_ok!(Network::do_register_validator(
            RuntimeOrigin::signed(coldkey.clone()),
            hotkey,
            reward_rate,
            None,
            None,
        ));

        let current_id = TotalValidatorIds::<Test>::get();

        // sanity check
        let validator = ValidatorsData::<Test>::get(current_id);
        assert_eq!(validator.delegate_account, None);

        let new_delegate_account_id = account(100);
        let delegate_rate = test_percent(2, 5);
        assert_err!(
            Network::update_validator_delegate_account(
                RuntimeOrigin::signed(account(100)),
                current_id,
                Some(new_delegate_account_id),
                Some(delegate_rate),
            ),
            Error::<Test>::NotKeyOwner
        );
    })
}

#[test]
fn test_update_delegate_account_requires_canonical_validator_coldkey() {
    new_test_ext().execute_with(|| {
        let coldkey = account(0);
        let hotkey = account(1);
        let reward_rate = test_percent(1, 20); // 5%
        fund_validator_registration(&coldkey);
        assert_ok!(Network::do_register_validator(
            RuntimeOrigin::signed(coldkey.clone()),
            hotkey,
            reward_rate,
            None,
            None,
        ));

        let current_id = TotalValidatorIds::<Test>::get();
        let new_delegate_account_id = account(100);
        let delegate_rate = test_percent(2, 5);

        ColdkeyValidatorId::<Test>::remove(&coldkey);

        assert_err!(
            Network::update_validator_delegate_account(
                RuntimeOrigin::signed(coldkey),
                current_id,
                Some(new_delegate_account_id),
                Some(delegate_rate),
            ),
            Error::<Test>::NotKeyOwner
        );

        let validator = ValidatorsData::<Test>::get(current_id);
        assert_eq!(validator.delegate_account, None);
    })
}

#[test]
fn test_update_delegate_account_invalid_delegate_account_parameters_error() {
    new_test_ext().execute_with(|| {
        let coldkey = account(0);
        let hotkey = account(1);
        let reward_rate = test_percent(1, 20); // 5%
        fund_validator_registration(&coldkey);
        assert_ok!(Network::do_register_validator(
            RuntimeOrigin::signed(coldkey.clone()),
            hotkey,
            reward_rate,
            None,
            None,
        ));

        let current_id = TotalValidatorIds::<Test>::get();

        // sanity check
        let validator = ValidatorsData::<Test>::get(current_id);
        assert_eq!(validator.delegate_account, None);

        assert_err!(
            Network::update_validator_delegate_account(
                RuntimeOrigin::signed(coldkey.clone()),
                current_id,
                None,
                None,
            ),
            Error::<Test>::InvalidDelegateAccountParameters
        );
    })
}

#[test]
fn test_update_delegate_account_delegate_account_id_none_error() {
    new_test_ext().execute_with(|| {
        let coldkey = account(0);
        let hotkey = account(1);
        let reward_rate = test_percent(1, 20); // 5%
        fund_validator_registration(&coldkey);
        assert_ok!(Network::do_register_validator(
            RuntimeOrigin::signed(coldkey.clone()),
            hotkey,
            reward_rate,
            None,
            None,
        ));

        let current_id = TotalValidatorIds::<Test>::get();

        // sanity check
        let validator = ValidatorsData::<Test>::get(current_id);
        assert_eq!(validator.delegate_account, None);

        assert_err!(
            Network::update_validator_delegate_account(
                RuntimeOrigin::signed(coldkey.clone()),
                current_id,
                None,
                Some(1),
            ),
            Error::<Test>::DelegateAccountIdIsNone
        );
    })
}

#[test]
fn test_update_delegate_account_delegate_account_rate_none_error() {
    new_test_ext().execute_with(|| {
        let coldkey = account(0);
        let hotkey = account(1);
        let reward_rate = test_percent(1, 20); // 5%
        fund_validator_registration(&coldkey);
        assert_ok!(Network::do_register_validator(
            RuntimeOrigin::signed(coldkey.clone()),
            hotkey,
            reward_rate,
            None,
            None,
        ));

        let current_id = TotalValidatorIds::<Test>::get();

        // sanity check
        let validator = ValidatorsData::<Test>::get(current_id);
        assert_eq!(validator.delegate_account, None);

        assert_err!(
            Network::update_validator_delegate_account(
                RuntimeOrigin::signed(coldkey.clone()),
                current_id,
                Some(account(100)),
                None,
            ),
            Error::<Test>::DelegateAccountRateIsNone
        );
    })
}

#[test]
fn test_update_delegate_account_delegate_account_cannot_be_hotkey_error() {
    new_test_ext().execute_with(|| {
        let coldkey = account(0);
        let hotkey = account(1);
        let reward_rate = test_percent(1, 20); // 5%
        fund_validator_registration(&coldkey);
        assert_ok!(Network::do_register_validator(
            RuntimeOrigin::signed(coldkey.clone()),
            hotkey.clone(),
            reward_rate,
            None,
            None,
        ));

        let current_id = TotalValidatorIds::<Test>::get();

        // sanity check
        let validator = ValidatorsData::<Test>::get(current_id);
        assert_eq!(validator.delegate_account, None);

        assert_err!(
            Network::update_validator_delegate_account(
                RuntimeOrigin::signed(coldkey.clone()),
                current_id,
                Some(hotkey),
                Some(1),
            ),
            Error::<Test>::DelegateAccountCannotBeHotkey
        );
    })
}

#[test]
fn test_register_subnet_node_delegate_account_cannot_be_hotkey_error() {
    new_test_ext().execute_with(|| {
        let coldkey = account(0);
        let hotkey = account(1);

        let delegate_account = DelegateAccount {
            account_id: hotkey.clone(),
            rate: 0,
        };

        let reward_rate = test_percent(1, 20); // 5%
        assert_err!(
            Network::do_register_validator(
                RuntimeOrigin::signed(coldkey.clone()),
                hotkey,
                reward_rate,
                Some(delegate_account),
                None,
            ),
            Error::<Test>::DelegateAccountCannotBeHotkey
        );
    })
}

#[test]
fn test_update_delegate_account_delegate_account_cannot_be_coldkey_error() {
    new_test_ext().execute_with(|| {
        let coldkey = account(0);
        let hotkey = account(1);
        let reward_rate = test_percent(1, 20); // 5%
        fund_validator_registration(&coldkey);
        assert_ok!(Network::do_register_validator(
            RuntimeOrigin::signed(coldkey.clone()),
            hotkey,
            reward_rate,
            None,
            None,
        ));

        let current_id = TotalValidatorIds::<Test>::get();

        // sanity check
        let validator = ValidatorsData::<Test>::get(current_id);
        assert_eq!(validator.delegate_account, None);

        assert_err!(
            Network::update_validator_delegate_account(
                RuntimeOrigin::signed(coldkey.clone()),
                current_id,
                Some(coldkey),
                Some(1),
            ),
            Error::<Test>::DelegateAccountCannotBeColdkey
        );
    })
}

#[test]
fn test_register_subnet_node_delegate_account_cannot_be_coldkey_error() {
    new_test_ext().execute_with(|| {
        let coldkey = account(0);

        let delegate_account = DelegateAccount {
            account_id: coldkey.clone(),
            rate: 0,
        };

        let hotkey = account(1);
        let reward_rate = test_percent(1, 20); // 5%
        assert_err!(
            Network::do_register_validator(
                RuntimeOrigin::signed(coldkey.clone()),
                hotkey,
                reward_rate,
                Some(delegate_account),
                None,
            ),
            Error::<Test>::DelegateAccountCannotBeColdkey
        );
    })
}

#[test]
fn test_update_delegate_account_invalid_delegate_account_rate_error() {
    new_test_ext().execute_with(|| {
        let coldkey = account(0);
        let hotkey = account(1);
        let reward_rate = test_percent(1, 20); // 5%
        fund_validator_registration(&coldkey);
        assert_ok!(Network::do_register_validator(
            RuntimeOrigin::signed(coldkey.clone()),
            hotkey,
            reward_rate,
            None,
            None,
        ));

        let current_id = TotalValidatorIds::<Test>::get();

        // sanity check
        let validator = ValidatorsData::<Test>::get(current_id);
        assert_eq!(validator.delegate_account, None);

        assert_err!(
            Network::update_validator_delegate_account(
                RuntimeOrigin::signed(coldkey.clone()),
                current_id,
                Some(account(100)),
                Some(0),
            ),
            Error::<Test>::InvalidDelegateAccountRate
        );

        assert_err!(
            Network::update_validator_delegate_account(
                RuntimeOrigin::signed(coldkey.clone()),
                current_id,
                Some(account(100)),
                Some(1000000000000000001),
            ),
            Error::<Test>::InvalidDelegateAccountRate
        );
    })
}

#[test]
fn test_register_subnet_node_delegate_account_invalid_delegate_account_rate_error() {
    new_test_ext().execute_with(|| {
        let delegate_account = DelegateAccount {
            account_id: account(99),
            rate: 0,
        };

        let coldkey = account(0);
        let hotkey = account(1);
        let reward_rate = test_percent(1, 20); // 5%
        assert_err!(
            Network::do_register_validator(
                RuntimeOrigin::signed(coldkey.clone()),
                hotkey.clone(),
                reward_rate,
                Some(delegate_account),
                None,
            ),
            Error::<Test>::InvalidDelegateAccountRate
        );

        let delegate_account = DelegateAccount {
            account_id: account(99),
            rate: 1000000000000000001,
        };

        assert_err!(
            Network::do_register_validator(
                RuntimeOrigin::signed(coldkey.clone()),
                hotkey,
                reward_rate,
                Some(delegate_account),
                None,
            ),
            Error::<Test>::InvalidDelegateAccountRate
        );
    })
}

#[test]
fn test_remove_delegate_account_balance() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let account_id = account(100);

        assert_eq!(DelegateAccountStake::<Test>::get(&account_id), 0);
        assert_eq!(TotalAccountDelegateStake::<Test>::get(), 0);

        assert_ok!(Network::increase_delegate_account_balance(&account_id, 100));

        assert_eq!(DelegateAccountStake::<Test>::get(&account_id), 100);
        assert_eq!(TotalAccountDelegateStake::<Test>::get(), 100);

        let block = System::block_number();

        assert_ok!(Network::remove_delegate_account_balance(
            RuntimeOrigin::signed(account_id.clone()),
            100,
        ));

        assert_eq!(
            *network_events().last().unwrap(),
            Event::DelegateBalanceRemoved {
                account_id: account_id.clone(),
                amount: 100,
            }
        );

        assert_eq!(DelegateAccountStake::<Test>::get(&account_id), 0);
        assert_eq!(TotalAccountDelegateStake::<Test>::get(), 0);

        let unbondings = StakeUnbondingLedger::<Test>::get(&account_id);
        assert_eq!(unbondings.len(), 1);
        let (ledger_block, ledger_balance) = unbondings.iter().next().unwrap();
        assert_eq!(
            *ledger_block,
            &block + StakeCooldownEpochs::<Test>::get() * EpochLength::get()
        );
        assert_eq!(ledger_balance.network, 100);
        assert_eq!(ledger_balance.overwatch, 0);
    })
}

#[test]
fn test_remove_delegate_account_balance_amount_zero_error() {
    new_test_ext().execute_with(|| {
        let account_id = account(100);

        assert_eq!(DelegateAccountStake::<Test>::get(&account_id), 0);
        assert_eq!(TotalAccountDelegateStake::<Test>::get(), 0);

        assert_ok!(Network::increase_delegate_account_balance(&account_id, 100));

        assert_eq!(DelegateAccountStake::<Test>::get(&account_id), 100);
        assert_eq!(TotalAccountDelegateStake::<Test>::get(), 100);

        assert_err!(
            Network::remove_delegate_account_balance(RuntimeOrigin::signed(account_id.clone()), 0,),
            Error::<Test>::AmountZero
        );

        assert_eq!(DelegateAccountStake::<Test>::get(&account_id), 100);
        assert_eq!(TotalAccountDelegateStake::<Test>::get(), 100);
    })
}

#[test]
fn test_remove_delegate_account_balance_not_enough_stake_error() {
    new_test_ext().execute_with(|| {
        let account_id = account(100);

        assert_eq!(DelegateAccountStake::<Test>::get(&account_id), 0);
        assert_eq!(TotalAccountDelegateStake::<Test>::get(), 0);

        assert_ok!(Network::increase_delegate_account_balance(&account_id, 100));

        assert_eq!(DelegateAccountStake::<Test>::get(&account_id), 100);
        assert_eq!(TotalAccountDelegateStake::<Test>::get(), 100);

        assert_err!(
            Network::remove_delegate_account_balance(
                RuntimeOrigin::signed(account_id.clone()),
                101,
            ),
            Error::<Test>::NotEnoughStakeToWithdraw
        );

        assert_eq!(DelegateAccountStake::<Test>::get(&account_id), 100);
        assert_eq!(TotalAccountDelegateStake::<Test>::get(), 100);
    })
}

#[test]
fn checked_delegate_account_mutations_do_not_partially_update_aggregate() {
    new_test_ext().execute_with(|| {
        let account_id = account(991);
        DelegateAccountStake::<Test>::insert(&account_id, 10);
        TotalAccountDelegateStake::<Test>::put(u128::MAX);

        assert_err!(
            Network::increase_delegate_account_balance(&account_id, 1),
            ArithmeticError::Overflow
        );
        assert_eq!(DelegateAccountStake::<Test>::get(&account_id), 10);
        assert_eq!(TotalAccountDelegateStake::<Test>::get(), u128::MAX);

        TotalAccountDelegateStake::<Test>::put(5);
        assert_err!(
            Network::decrease_delegate_account_balance(&account_id, 6),
            ArithmeticError::Underflow
        );
        assert_eq!(DelegateAccountStake::<Test>::get(&account_id), 10);
        assert_eq!(TotalAccountDelegateStake::<Test>::get(), 5);
    });
}
