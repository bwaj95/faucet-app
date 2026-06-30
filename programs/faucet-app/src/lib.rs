use anchor_lang::prelude::*;
use anchor_spl::{
    associated_token::AssociatedToken,
    token::{self, Mint, MintTo, Token, TokenAccount},
};

declare_id!("4hpLzwVFbWqD1j9WKtx26S2QZSZ2s2FSFW2Ef3TrMRX1");

#[program]
pub mod faucet_app {
    use anchor_spl::token::{mint_to, MintTo, TransferChecked};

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
}

// State
#[account]
pub struct Vault {
    pub authority: Pubkey,
}
impl Vault {
    pub const INIT_SPACE: usize = 32;
}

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
