use anchor_lang::prelude::*;
use anchor_spl::{
    associated_token::AssociatedToken,
    token::{self, Mint, MintTo, Token, TokenAccount, TransferChecked},
};

use crate::constants::{APR_BPS, BASIS_POINTS, SECONDS_PER_YEAR, UNSTAKE_FEE_BPS};

pub mod constants;

declare_id!("4hpLzwVFbWqD1j9WKtx26S2QZSZ2s2FSFW2Ef3TrMRX1");

#[error_code]
pub enum FaucetError {
    #[msg("Invalid authority provided.")]
    AuthorityError,

    #[msg("The provided stake account does not have enough funds.")]
    InsufficientStakeError,
}

#[program]
pub mod faucet_app {
    use anchor_spl::token::{MintTo, TransferChecked};

    use super::*;

    pub fn initialize_mint(_ctx: Context<InitializeMint>) -> Result<()> {
        Ok(())
    }

    pub fn request_tokens(ctx: Context<RequestMint>) -> Result<()> {
        const FAUCET_AMOUNT: u64 = 100_000_000;

        let bump: u8 = ctx.bumps.faucet;

        let signer_seeds: &[&[u8]] = &[b"faucet", &[bump]];
        let signer = &[signer_seeds];

        // need to cpi the token program to mint tokens to the ata
        // need to cpi the assoc token prog to create the ata, but that is internally done by anchor

        let cpi_accounts = MintTo {
            mint: ctx.accounts.mint.to_account_info(),
            to: ctx.accounts.user_ata.to_account_info(),
            authority: ctx.accounts.faucet.to_account_info(),
        };

        // cpi to token program to mint tokens
        let cpi_program = ctx.accounts.token_program.to_account_info().key();

        // what is this to_account_info() being used everywhere ???

        let cpi_ctx = CpiContext::new(cpi_program, cpi_accounts).with_signer(signer);

        // mint_to CPI
        token::mint_to(cpi_ctx, FAUCET_AMOUNT)?;

        Ok(())
    }

    pub fn initialize_vault(ctx: Context<InitializeVault>) -> Result<()> {
        let vault = &mut ctx.accounts.vault;

        vault.authority = ctx.accounts.authority.key();

        Ok(())
    }

    pub fn request_deposit(ctx: Context<RequestDeposit>) -> Result<()> {
        // do a cpi to token program to transfer from alice ata to vault ata

        let cpi_accounts = TransferChecked {
            from: ctx.accounts.user_ata.to_account_info(), // alice ata
            authority: ctx.accounts.authority.to_account_info(), // alice wallet
            to: ctx.accounts.vault_ata.to_account_info(),  // vault ata
            mint: ctx.accounts.mint.to_account_info(),     // chat mint
        };
        let cpi_program = ctx.accounts.token_program.to_account_info().key();

        // where to put alice signer ??
        let cpi_ctx = CpiContext::new(cpi_program, cpi_accounts);

        token::transfer_checked(cpi_ctx, 50_000_000, 6)?;

        Ok(())
    }

    pub fn request_withdraw(ctx: Context<RequestWithdraw>) -> Result<()> {
        // do cpi to token program to transfer amount from vault_ata to alice_ata
        // with signer vault pda

        let bump: u8 = ctx.bumps.vault;
        let authority_key = ctx.accounts.authority.key();
        let signer_seeds: &[&[u8]] = &[b"vault", authority_key.as_ref(), &[bump]];
        let signer = &[signer_seeds];

        let cpi_accounts = TransferChecked {
            from: ctx.accounts.vault_ata.to_account_info(),
            authority: ctx.accounts.vault.to_account_info(),
            to: ctx.accounts.user_ata.to_account_info(),
            mint: ctx.accounts.mint.to_account_info(),
        };
        let cpi_program = ctx.accounts.token_program.to_account_info().key();

        let cpi_ctx = CpiContext::new(cpi_program, cpi_accounts).with_signer(signer);

        token::transfer_checked(cpi_ctx, 20_000_000, 6)?;

        Ok(())
    }

    pub fn request_stake(mut ctx: Context<RequestStake>, amount: u64) -> Result<()> {
        // if vault pda already has some tokens, then calculate reward and mint it to alice ata
        // do a cpi from alice ata to vault pda. edit the stake pda with details

        if ctx.accounts.stake.authority == Pubkey::default() {
            // First initialization
            ctx.accounts.stake.authority = ctx.accounts.authority.key();
        } else {
            require!(
                ctx.accounts.stake.authority == ctx.accounts.authority.key(),
                FaucetError::AuthorityError
            );
        }

        let rewards = calculate_rewards_from_stake(&ctx.accounts.stake)?;

        if rewards > 0 {
            mint_rewards(
                &ctx.accounts.token_program.to_account_info(),
                &ctx.accounts.mint.to_account_info(),
                &ctx.accounts.user_ata.to_account_info(),
                &ctx.accounts.faucet.to_account_info(),
                ctx.bumps.faucet,
                rewards,
            )?;
        }

        transfer_deposit(&ctx, amount)?;

        update_stake_metadata(&mut ctx, amount)?;

        Ok(())
    }

    pub fn withdraw_stake(mut ctx: Context<WithdrawStake>) -> Result<()> {
        require!(
            ctx.accounts.stake.authority == ctx.accounts.authority.key(),
            FaucetError::AuthorityError
        );

        let rewards = calculate_rewards_from_stake(&ctx.accounts.stake)?;

        if rewards > 0 {
            mint_rewards(
                &ctx.accounts.token_program.to_account_info(),
                &ctx.accounts.mint.to_account_info(),
                &ctx.accounts.user_ata.to_account_info(),
                &ctx.accounts.faucet.to_account_info(),
                ctx.bumps.faucet,
                rewards,
            )?;
        }

        withdraw_deposit(&ctx)?;

        update_unstake_metadata(&mut ctx)?;

        Ok(())
    }
}

// Helper funtions
pub fn calculate_rewards_from_stake(stake: &Account<Stake>) -> Result<u64> {
    if stake.principal_staked == 0 {
        return Ok(0u64);
    }
    let clock = Clock::get()?;
    let elapsed = u64::try_from(clock.unix_timestamp - stake.stake_start_time)?;

    let principal = stake.principal_staked;
    let rewards = principal
        .checked_mul(APR_BPS)
        .unwrap()
        .checked_mul(elapsed)
        .unwrap()
        .checked_div(BASIS_POINTS)
        .unwrap()
        .checked_div(SECONDS_PER_YEAR)
        .unwrap();

    Ok(rewards)
}

pub fn calculate_fee(ctx: &Context<WithdrawStake>) -> Result<u64> {
    if ctx.accounts.stake.principal_staked == 0 {
        return Ok(0u64);
    }

    let principal = ctx.accounts.stake.principal_staked;
    let fee = principal
        .checked_mul(UNSTAKE_FEE_BPS)
        .unwrap()
        .checked_div(BASIS_POINTS)
        .unwrap();

    Ok(fee)
}

pub fn mint_rewards<'info>(
    token_program: &AccountInfo<'info>,
    mint: &AccountInfo<'info>,
    user_ata: &AccountInfo<'info>,
    faucet: &AccountInfo<'info>,
    faucet_bump: u8,
    rewards: u64,
) -> Result<()> {
    // mint the rewards from mint to alice ata
    // do cpi to token program

    // signer_seeds - faucet pda is the mint authority.
    // so it should sign to mint the tokens

    let signer_seeds: &[&[u8]] = &[b"faucet", &[faucet_bump]];
    let seeds = &[signer_seeds];

    // cpi_program
    let cpi_program = token_program.to_account_info();

    // cpi_accounts
    let cpi_accounts = MintTo {
        mint: mint.to_account_info(),
        to: user_ata.to_account_info(),
        authority: faucet.to_account_info(),
    };

    // cpi_context
    let cpi_ctx = CpiContext::new(cpi_program.key(), cpi_accounts).with_signer(seeds);

    // mint_to
    token::mint_to(cpi_ctx, rewards)?;

    Ok(())
}

pub fn transfer_deposit(ctx: &Context<RequestStake>, amount: u64) -> Result<()> {
    // cpi TransferChecked from alice_ata to vault_ata.
    // auto signed by alice as alice is the authority

    let cpi_program = ctx.accounts.token_program.to_account_info().key();

    let cpi_accounts = TransferChecked {
        from: ctx.accounts.user_ata.to_account_info(),
        authority: ctx.accounts.authority.to_account_info(),
        to: ctx.accounts.vault_ata.to_account_info(),
        mint: ctx.accounts.mint.to_account_info(),
    };

    let cpi_ctx = CpiContext::new(cpi_program, cpi_accounts);

    // transfer
    token::transfer_checked(cpi_ctx, amount, ctx.accounts.mint.decimals)?;

    Ok(())
}

pub fn withdraw_deposit(ctx: &Context<WithdrawStake>) -> Result<()> {
    // calculate fee and cpi transfer checked to treasury ata
    // cpi TransferChecked from vault ata to alice ata
    // both signed by vault pda

    let bump = ctx.bumps.vault;
    let authority_key = ctx.accounts.authority.key();
    let signer_seeds: &[&[u8]] = &[b"vault", authority_key.as_ref(), &[bump]];
    let seeds = &[signer_seeds];

    let fee = calculate_fee(ctx)?;
    let unstake_amount = ctx
        .accounts
        .stake
        .principal_staked
        .checked_sub(fee)
        .ok_or(error!(FaucetError::InsufficientStakeError))?;

    let cpi_program = ctx.accounts.token_program.key();

    let fee_transfer_accounts = TransferChecked {
        from: ctx.accounts.vault_ata.to_account_info(),
        authority: ctx.accounts.vault.to_account_info(),
        to: ctx.accounts.treasury_ata.to_account_info(),
        mint: ctx.accounts.mint.to_account_info(),
    };

    let unstake_transfer_accounts = TransferChecked {
        from: ctx.accounts.vault_ata.to_account_info(),
        authority: ctx.accounts.vault.to_account_info(),
        to: ctx.accounts.user_ata.to_account_info(),
        mint: ctx.accounts.mint.to_account_info(),
    };

    let fee_cpi_ctx = CpiContext::new(cpi_program, fee_transfer_accounts).with_signer(seeds);
    let unstake_cpi_ctx =
        CpiContext::new(cpi_program, unstake_transfer_accounts).with_signer(seeds);

    token::transfer_checked(fee_cpi_ctx, fee, ctx.accounts.mint.decimals)?;
    token::transfer_checked(unstake_cpi_ctx, unstake_amount, ctx.accounts.mint.decimals)?;

    Ok(())
}

pub fn update_stake_metadata(ctx: &mut Context<RequestStake>, amount: u64) -> Result<()> {
    let clock = Clock::get()?;
    ctx.accounts.stake.principal_staked += amount;
    ctx.accounts.stake.stake_start_time = clock.unix_timestamp;

    Ok(())
}

pub fn update_unstake_metadata(ctx: &mut Context<WithdrawStake>) -> Result<()> {
    ctx.accounts.stake.principal_staked = 0;
    ctx.accounts.stake.stake_start_time = 0;

    Ok(())
}

// State
#[account]
pub struct Vault {
    pub authority: Pubkey,
}
impl Vault {
    pub const INIT_SPACE: usize = 32;
}

#[account]
#[derive(InitSpace)]
pub struct Stake {
    pub authority: Pubkey,
    pub principal_staked: u64,
    pub stake_start_time: i64,
}

#[account]
#[derive(InitSpace)]
pub struct Treasury {}

// Instructions

#[derive(Accounts)]
pub struct InitializeMint<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    // mint pda - account onchain
    #[account(
        init,
        payer = authority,
        mint::authority = faucet,
        mint::decimals = 6,
        seeds = [b"mint"],
        bump
    )]
    pub mint: Account<'info, Mint>,

    /// CHECK: faucet pda - only address, no account onchain
    #[account(
        seeds=[b"faucet"],
        bump
    )]
    pub faucet: UncheckedAccount<'info>,

    // system prog
    pub system_program: Program<'info, System>,

    // token prg
    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct RequestMint<'info> {
    // authority signer
    #[account(mut)]
    pub authority: Signer<'info>,

    // mint pda
    #[account(
        mut,
        seeds=[b"mint"],
        bump
    )]
    pub mint: Account<'info, Mint>,

    /// CHECK: faucet pda
    #[account(
        seeds=[b"faucet"],
        bump
    )]
    pub faucet: UncheckedAccount<'info>,

    // user ata pda
    #[account(
        init_if_needed,
        payer = authority,
        associated_token::mint = mint,
        associated_token::authority = authority
    )]
    pub user_ata: Account<'info, TokenAccount>,

    // system prog
    pub system_program: Program<'info, System>,

    // token prg
    pub token_program: Program<'info, Token>,

    // associated token program
    pub associated_token_program: Program<'info, AssociatedToken>,
}

#[derive(Accounts)]
pub struct InitializeVault<'info> {
    //  authority
    #[account(mut)]
    pub authority: Signer<'info>,

    // vault
    #[account(
    init,
    payer = authority,
    space = 8 + Vault::INIT_SPACE,
    seeds = [
        b"vault",
        authority.key().as_ref()
    ],
    bump
)]
    pub vault: Account<'info, Vault>,

    // sys prog
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct RequestDeposit<'info> {
    // authority alice
    #[account(mut)]
    pub authority: Signer<'info>,

    // source token mint - to derive the pda of vault-alice-token_ata
    #[account(
            seeds=[b"mint"], 
            bump
        )]
    pub mint: Account<'info, Mint>,

    // alice source ata. will have the tokens already. mut to debit tokens.
    #[account(
        mut,
        associated_token::mint = mint,
        associated_token::authority = authority
    )]
    pub user_ata: Account<'info, TokenAccount>,

    // vault pda - to use as authority for vault_ata
    #[account(
        constraint = vault.authority == authority.key(), // redundant, but ok
        seeds=[b"vault", authority.key().as_ref()],
        bump
    )]
    pub vault: Account<'info, Vault>,

    // alice destination vault token ata - authority alice
    #[account(
        init_if_needed,
        payer=authority,
        associated_token::mint = mint,
        associated_token::authority = vault
    )]
    pub vault_ata: Account<'info, TokenAccount>,

    // system prog
    pub system_program: Program<'info, System>,

    // token prog
    pub token_program: Program<'info, Token>,

    // assoc token prog
    pub associated_token_program: Program<'info, AssociatedToken>,
}

#[derive(Accounts)]
pub struct RequestWithdraw<'info> {
    // authority
    #[account(mut)]
    pub authority: Signer<'info>,

    // chat mint
    #[account(
        seeds=[b"mint"],
        bump
    )]
    pub mint: Account<'info, Mint>,

    //  alice ata - destination
    #[account(
        mut,
        associated_token::mint = mint,
        associated_token::authority = authority
    )]
    pub user_ata: Account<'info, TokenAccount>,

    // vault - owns alice ata, so pda signing
    #[account(
        seeds=[b"vault", authority.key().as_ref()],
        bump
    )]
    pub vault: Account<'info, Vault>,

    // vault ata - source
    #[account(
        mut,
        associated_token::mint = mint,
        associated_token::authority = vault
    )]
    pub vault_ata: Account<'info, TokenAccount>,

    // system prog
    pub system_program: Program<'info, System>,

    // token prog
    pub token_program: Program<'info, Token>,

    // assoc token prog
    pub associated_token_program: Program<'info, AssociatedToken>,
}

#[derive(Accounts)]
pub struct RequestStake<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    // mint
    #[account(
        mut,
        seeds=[b"mint"],
        bump
    )]
    pub mint: Account<'info, Mint>,

    /// CHECK: faucet pda - because it is the mint authority
    #[account(
        seeds=[b"faucet"],
        bump
    )]
    pub faucet: UncheckedAccount<'info>,

    // alice ata - source of tokens
    #[account(
        mut,
        associated_token::authority = authority,
        associated_token::mint = mint
    )]
    pub user_ata: Account<'info, TokenAccount>,

    // vault pda
    #[account(
        seeds=[b"vault", authority.key().as_ref()],
        bump
    )]
    pub vault: Account<'info, Vault>,

    // vault mint ata
    #[account(
        init_if_needed,
        payer = authority,
        associated_token::mint = mint,
        associated_token::authority = vault
    )]
    pub vault_ata: Account<'info, TokenAccount>,

    // stake pda for mint. not stake mint ata.
    // store data, not tokens.
    #[account(
        init_if_needed,
        payer= authority,
        space= 8 + Stake::INIT_SPACE,
        seeds=[b"stake", authority.key().as_ref(), mint.key().as_ref()],
        bump
    )]
    pub stake: Account<'info, Stake>,

    // system prog
    pub system_program: Program<'info, System>,

    // token prog
    pub token_program: Program<'info, Token>,

    // assoc token prog
    pub associated_token_program: Program<'info, AssociatedToken>,
}

#[derive(Accounts)]
pub struct WithdrawStake<'info> {
    // authority
    #[account(mut)]
    pub authority: Signer<'info>,

    // mint
    #[account(
        seeds=[b"mint"],
        bump
    )]
    pub mint: Account<'info, Mint>,

    /// CHECK: faucet pda - because it is the mint authority
    #[account(
        seeds=[b"faucet"],
        bump
    )]
    pub faucet: UncheckedAccount<'info>,

    // alice ata - to transfer the staked tokens
    #[account(
        mut,
        associated_token::mint = mint,
        associated_token::authority = authority
    )]
    pub user_ata: Account<'info, TokenAccount>,

    // vault pda - authority to sign the vault ata
    #[account(
        seeds=[b"vault", authority.key().as_ref()],
        bump
    )]
    pub vault: Account<'info, Vault>,

    // vault ata - where the staked tokens exist
    #[account(
        init_if_needed,
        payer = authority,
        associated_token::mint = mint,
        associated_token::authority = vault,
    )]
    pub vault_ata: Account<'info, TokenAccount>,

    // stake pda - edit stake position
    #[account(
        mut,
        constraint = stake.authority == authority.key(),
        seeds=[b"stake", authority.key().as_ref(), mint.key().as_ref()],
        bump
    )]
    pub stake: Account<'info, Stake>,

    /** Treasury Init paid by alice for now.
     * Should use admin wallet, access control, initialization instructions. */
    // treasury pda
    #[account(
        init_if_needed,
        payer = authority,
        space = 8 + Treasury::INIT_SPACE,
        seeds=[b"treasury"],
        bump
    )]
    pub treasury: Account<'info, Treasury>,

    // treasury ata - to transfer the unstake fee
    #[account(
        init_if_needed,
        payer = authority,
        associated_token::mint = mint,
        associated_token::authority = treasury
    )]
    pub treasury_ata: Account<'info, TokenAccount>,

    // system program
    pub system_program: Program<'info, System>,

    // token prog
    pub token_program: Program<'info, Token>,

    // assoc token prog
    pub associated_token_program: Program<'info, AssociatedToken>,
}
