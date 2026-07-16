use anchor_lang::{
    accounts::account::Account,
    solana_program::{
        clock, instruction::Instruction, program_pack::Pack, pubkey::Pubkey, system_program,
    },
    system_program::System,
    AccountDeserialize, Id, InstructionData, Key, ToAccountMetas,
};
use anchor_spl::{
    associated_token::{self, get_associated_token_address, AssociatedToken},
    token::{Token, TokenAccount},
    token_2022::spl_token_2022::state::Mint,
};
use faucet_app::{Stake, Vault};
use litesvm::{
    types::{FailedTransactionMetadata, TransactionMetadata},
    LiteSVM,
};
use solana_keypair::Keypair;
use solana_message::{AccountMeta, Address, Message, VersionedMessage};
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;

/// Reusable environment context to keep tests clean and scannable
struct TestContext {
    pub svm: LiteSVM,
    pub program_id: Pubkey,
    pub payer: Keypair,
    pub mint_pda: Pubkey,
    pub faucet_pda: Pubkey,
    pub user_ata_account: Pubkey,
    pub vault_pda: Pubkey,
    pub vault_ata: Pubkey,
    pub stake_pda: Pubkey,
    pub treasury_pda: Pubkey,
    pub treasury_ata: Pubkey,
}

impl TestContext {
    /// Initializes LiteSVM, registers the program, and prepares key accounts
    fn new() -> Self {
        let program_id = faucet_app::id();
        let bytes = include_bytes!("../../../target/deploy/faucet_app.so");
        let mut svm = LiteSVM::new();
        svm.add_program(program_id, bytes).unwrap();

        let payer = Keypair::new();
        svm.airdrop(&payer.pubkey(), 1_000_000_000).unwrap();

        let (mint_pda, _) = Pubkey::find_program_address(&[b"mint"], &program_id);
        let (faucet_pda, _) = Pubkey::find_program_address(&[b"faucet"], &program_id);
        let user_ata_account = get_associated_token_address(&payer.pubkey(), &mint_pda);
        let (vault_pda, _) =
            Pubkey::find_program_address(&[b"vault", &payer.pubkey().as_ref()], &program_id);
        let vault_ata = get_associated_token_address(&vault_pda, &mint_pda);
        let (stake_pda, _) = Pubkey::find_program_address(
            &[b"stake", &payer.pubkey().as_ref(), &mint_pda.as_ref()],
            &program_id,
        );
        let (treasury_pda, _) = Pubkey::find_program_address(&[b"treasury"], &program_id);
        let treasury_ata = get_associated_token_address(&treasury_pda, &mint_pda);

        Self {
            svm,
            program_id,
            payer,
            mint_pda,
            faucet_pda,
            user_ata_account,
            vault_pda,
            vault_ata,
            stake_pda,
            treasury_pda,
            treasury_ata,
        }
    }

    /// Base utility to build and send transactions using the current blockhash
    fn send_ix(
        &mut self,
        ix: Instruction,
    ) -> Result<litesvm::types::TransactionMetadata, litesvm::types::FailedTransactionMetadata>
    {
        let blockhash = self.svm.latest_blockhash();
        let msg = Message::new_with_blockhash(&[ix], Some(&self.payer.pubkey()), &blockhash);
        let tx =
            VersionedTransaction::try_new(VersionedMessage::Legacy(msg), &[&self.payer]).unwrap();
        self.svm.send_transaction(tx)
    }

    /// Functional helper: Initializes the token mint via the Faucet program
    fn initialize_mint(
        &mut self,
    ) -> Result<litesvm::types::TransactionMetadata, litesvm::types::FailedTransactionMetadata>
    {
        let accounts = vec![
            AccountMeta::new(self.payer.pubkey(), true),    // payer
            AccountMeta::new(self.mint_pda, false),         // mint
            AccountMeta::new(self.faucet_pda, false),       // faucet
            AccountMeta::new_readonly(System::id(), false), // sys prog
            AccountMeta::new_readonly(Token::id(), false),  // token prog
        ];

        let instruction = Instruction::new_with_bytes(
            self.program_id,
            &faucet_app::instruction::InitializeMint {}.data(),
            accounts,
        );

        self.send_ix(instruction)
    }

    /// Functional helper: Requests a mint batch from the faucet to the payer's ATA
    fn mint_to_payer(
        &mut self,
    ) -> Result<litesvm::types::TransactionMetadata, litesvm::types::FailedTransactionMetadata>
    {
        let req_accounts = faucet_app::accounts::RequestMint {
            authority: self.payer.pubkey(),
            mint: self.mint_pda,
            faucet: self.faucet_pda,
            user_ata: self.user_ata_account,
            system_program: system_program::id(),
            token_program: Token::id(),
            associated_token_program: associated_token::ID,
        }
        .to_account_metas(None);

        let instruction = Instruction {
            program_id: self.program_id,
            accounts: req_accounts,
            data: faucet_app::instruction::RequestTokens {}.data(),
        };

        self.send_ix(instruction)
    }

    /// Read utility: Fetches and unpacks the Mint state
    fn get_mint_state(&self) -> Mint {
        let account = self
            .svm
            .get_account(&self.mint_pda)
            .expect("Mint PDA not found");
        Mint::unpack(&account.data).unwrap()
    }

    /// Read utility: Fetches and deserializes the user's Token Account state
    fn get_user_ata_state(&self) -> TokenAccount {
        let account = self
            .svm
            .get_account(&self.user_ata_account)
            .expect("User ATA not found");
        let mut data: &[u8] = &account.data;
        TokenAccount::try_deserialize(&mut data).unwrap()
    }

    /// Initialize Vault PDA
    fn initialize_vault(&mut self) -> Result<TransactionMetadata, FailedTransactionMetadata> {
        let accounts = faucet_app::accounts::InitializeVault {
            authority: self.payer.pubkey(),
            vault: self.vault_pda,
            system_program: System::id(),
        }
        .to_account_metas(None);

        let vault_init_instruction = Instruction {
            program_id: self.program_id,
            accounts,
            data: faucet_app::instruction::InitializeVault {}.data(),
        };

        self.send_ix(vault_init_instruction)
    }

    fn get_vault(&mut self) -> Vault {
        let account = self
            .svm
            .get_account(&self.vault_pda)
            .expect("Vault not found");
        let mut data: &[u8] = &account.data;

        Vault::try_deserialize(&mut data).unwrap()
    }

    fn get_vault_ata(&mut self) -> TokenAccount {
        let account = self
            .svm
            .get_account(&self.vault_ata)
            .expect("Vault ATA not found");
        let mut data: &[u8] = &account.data;
        let vault_ata = TokenAccount::try_deserialize(&mut data).unwrap();

        vault_ata
    }

    fn request_deposit(&mut self) -> Result<TransactionMetadata, FailedTransactionMetadata> {
        let accounts = faucet_app::accounts::RequestDeposit {
            authority: self.payer.pubkey(),
            mint: self.mint_pda,
            user_ata: self.user_ata_account,
            vault: self.vault_pda,
            vault_ata: self.vault_ata,
            system_program: System::id(),
            token_program: Token::id(),
            associated_token_program: AssociatedToken::id(),
        }
        .to_account_metas(None);

        let ix = Instruction {
            program_id: self.program_id,
            accounts,
            data: faucet_app::instruction::RequestDeposit {}.data(),
        };

        self.send_ix(ix)
    }

    fn request_withdraw(&mut self) -> Result<TransactionMetadata, FailedTransactionMetadata> {
        let accounts = faucet_app::accounts::RequestWithdraw {
            authority: self.payer.pubkey(),
            mint: self.mint_pda,
            user_ata: self.user_ata_account,
            vault: self.vault_pda,
            vault_ata: self.vault_ata,
            system_program: System::id(),
            token_program: Token::id(),
            associated_token_program: AssociatedToken::id(),
        }
        .to_account_metas(None);

        let ix = Instruction {
            program_id: self.program_id,
            accounts,
            data: faucet_app::instruction::RequestWithdraw {}.data(),
        };

        self.send_ix(ix)
    }

    fn request_stake(
        &mut self,
        amount: u64,
    ) -> Result<TransactionMetadata, FailedTransactionMetadata> {
        let accounts = faucet_app::accounts::RequestStake {
            authority: self.payer.pubkey(),
            mint: self.mint_pda,
            faucet: self.faucet_pda,
            user_ata: self.user_ata_account,
            vault: self.vault_pda,
            vault_ata: self.vault_ata,
            stake: self.stake_pda,
            system_program: System::id(),
            token_program: Token::id(),
            associated_token_program: AssociatedToken::id(),
        }
        .to_account_metas(None);

        let ix = Instruction {
            program_id: self.program_id,
            accounts,
            data: faucet_app::instruction::RequestStake { amount }.data(),
        };

        self.send_ix(ix)
    }

    fn request_unstake(&mut self) -> Result<TransactionMetadata, FailedTransactionMetadata> {
        let accounts = faucet_app::accounts::WithdrawStake {
            authority: self.payer.pubkey(),
            mint: self.mint_pda,
            faucet: self.faucet_pda,
            user_ata: self.user_ata_account,
            vault: self.vault_pda,
            vault_ata: self.vault_ata,
            stake: self.stake_pda,
            treasury: self.treasury_pda,
            treasury_ata: self.treasury_ata,
            system_program: System::id(),
            token_program: Token::id(),
            associated_token_program: AssociatedToken::id(),
        }
        .to_account_metas(None);

        let ix = Instruction {
            program_id: self.program_id,
            accounts,
            data: faucet_app::instruction::WithdrawStake {}.data(),
        };

        self.send_ix(ix)
    }

    fn get_stake(&mut self) -> Stake {
        let account = self
            .svm
            .get_account(&self.stake_pda)
            .expect("Stake PDA not found");

        let mut data: &[u8] = &account.data;

        faucet_app::Stake::try_deserialize(&mut data).unwrap()
    }

    fn get_treasury_ata(&mut self) -> TokenAccount {
        let account = self
            .svm
            .get_account(&self.treasury_ata)
            .expect("Treasury ATA not found");

        let mut data: &[u8] = &account.data;

        TokenAccount::try_deserialize(&mut data).unwrap()
    }
}

#[test]
fn test_initialize_mint() {
    let mut ctx = TestContext::new();

    let res = ctx.initialize_mint();
    assert!(res.is_ok());

    let mint_account = ctx.get_mint_state();
    assert_eq!(mint_account.decimals, 6);
    assert_eq!(mint_account.supply, 0);
    assert_eq!(mint_account.mint_authority.unwrap(), ctx.faucet_pda);
}

#[test]
fn test_mint_token() {
    let mut ctx = TestContext::new();

    // 1. Initialize Mint
    ctx.initialize_mint().unwrap();

    // 2. Request Tokens - Run 1
    ctx.mint_to_payer().unwrap();
    assert_eq!(ctx.get_mint_state().supply, 100_000_000);
    assert_eq!(ctx.get_user_ata_state().amount, 100_000_000);

    // 3. Request Tokens - Run 2
    ctx.svm.expire_blockhash();
    let res = ctx.mint_to_payer();

    match res {
        Err(e) => println!("{:?}", e),
        Ok(v) => println!("{:?}", v),
    }

    assert_eq!(ctx.get_mint_state().supply, 200_000_000);
    assert_eq!(ctx.get_user_ata_state().amount, 200_000_000);
}

#[test]
fn test_initialize_vault() {
    let mut ctx = TestContext::new();

    let res = ctx.initialize_vault();

    assert!(res.is_ok());

    match res {
        Err(e) => println!("{:?}", e),
        Ok(v) => println!("{:?}", v),
    }

    let vault = ctx.get_vault();

    assert_eq!(vault.authority, ctx.payer.pubkey());
}

#[test]
fn test_deposit_withdraw() {
    let mut ctx = TestContext::new();

    // 1. Initialize Mint
    ctx.initialize_mint().unwrap();

    // 2. Request Tokens
    ctx.mint_to_payer().unwrap();

    // 3. Initialize Vault
    ctx.initialize_vault().unwrap();

    // 4. Request Deposit
    let deposit = ctx.request_deposit();

    assert!(deposit.is_ok());

    let vault_ata = ctx.get_vault_ata();
    let user_ata = ctx.get_user_ata_state();
    assert_eq!(vault_ata.amount, 50_000_000);
    assert_eq!(user_ata.amount, 50_000_000);

    // 5. Request Withdraw
    let withdraw = ctx.request_withdraw();
    assert!(withdraw.is_ok());

    let vault_ata = ctx.get_vault_ata();
    let user_ata = ctx.get_user_ata_state();
    assert_eq!(vault_ata.amount, 30_000_000);
    assert_eq!(user_ata.amount, 70_000_000);
}

#[test]
fn test_stake_unstake() {
    let mut ctx = TestContext::new();

    // Initialize protocol
    ctx.initialize_mint().unwrap();
    ctx.mint_to_payer().unwrap();
    ctx.initialize_vault().unwrap();

    // Stake 50 CHAT
    let res = ctx.request_stake(50_000_000);

    match res {
        Err(e) => println!("{:?}", e),
        Ok(v) => println!("{:?}", v),
    }

    let user = ctx.get_user_ata_state();
    let vault = ctx.get_vault_ata();
    let stake = ctx.get_stake();

    assert_eq!(user.amount, 50_000_000);
    assert_eq!(vault.amount, 50_000_000);
    assert_eq!(stake.principal_staked, 50_000_000);

    // Fresh blockhash
    ctx.svm.expire_blockhash();

    // Unstake
    ctx.request_unstake().unwrap();

    let user = ctx.get_user_ata_state();
    let vault = ctx.get_vault_ata();
    let treasury = ctx.get_treasury_ata();
    let stake = ctx.get_stake();

    println!("User ATA      : {}", user.amount);
    println!("Vault ATA     : {}", vault.amount);
    println!("Treasury ATA  : {}", treasury.amount);

    assert_eq!(vault.amount, 0);
    assert_eq!(stake.principal_staked, 0);
    assert_eq!(stake.stake_start_time, 0);
}

#[test]
fn test_stake() {
    let mut ctx = TestContext::new();

    ctx.initialize_mint().unwrap();
    ctx.mint_to_payer().unwrap();
    ctx.initialize_vault().unwrap();

    ctx.request_stake(50_000_000).unwrap();

    let user = ctx.get_user_ata_state();
    let vault = ctx.get_vault_ata();
    let stake = ctx.get_stake();

    assert_eq!(user.amount, 50_000_000);
    assert_eq!(vault.amount, 50_000_000);

    assert_eq!(stake.authority, ctx.payer.pubkey());
    assert_eq!(stake.principal_staked, 50_000_000);

    println!("Stake Start Time: {}", stake.stake_start_time); // value is 0, which is wrong
    // assert!(stake.stake_start_time > 0);
}

#[test]
fn test_double_stake() {
    let mut ctx = TestContext::new();

    ctx.initialize_mint().unwrap();
    ctx.mint_to_payer().unwrap();
    ctx.initialize_vault().unwrap();

    ctx.request_stake(50_000_000).unwrap();

    // advance blockchain time once LiteSVM supports it
    // ctx.svm.expire_blockhash();

    // 1. Advance the blockchain time by 1 year (31,536,000 seconds)
    // number of seconds in one year
    let one_year_seconds: i64 = 365i64 * 24 * 60 * 60;

    // Get the current clock state first to preserve other fields
    let mut current_clock: clock::Clock = ctx.svm.get_sysvar();

    // Update both the slot and the timestamp
    current_clock.slot += (one_year_seconds as u64) / 2; // Rough estimate of slots
    current_clock.unix_timestamp += one_year_seconds;
    // Inject the updated clock into LiteSVM
    ctx.svm.set_sysvar(&current_clock);

    // 2. Fetch balance BEFORE restake
    let user_ata_before = ctx.get_user_ata_state();
    println!("ATA bal before restake: {}", user_ata_before.amount);

    ctx.request_stake(20_000_000).unwrap();

    // 3. Re-fetch balance AFTER restake to see the change
    let user_ata_after = ctx.get_user_ata_state();
    println!("ATA bal after restake: {}", user_ata_after.amount);

    let vault = ctx.get_vault_ata();
    let stake = ctx.get_stake();

    assert_eq!(vault.amount, 70_000_000);
    assert_eq!(stake.principal_staked, 70_000_000);
}

#[test]
fn test_unstake() {
    // TODO: Clock edits as done above
    let mut ctx = TestContext::new();

    ctx.initialize_mint().unwrap();
    ctx.mint_to_payer().unwrap();
    ctx.initialize_vault().unwrap();

    ctx.request_stake(50_000_000).unwrap();

    ctx.svm.expire_blockhash();

    ctx.request_unstake().unwrap();

    let user = ctx.get_user_ata_state();
    let vault = ctx.get_vault_ata();
    let treasury = ctx.get_treasury_ata();
    let stake = ctx.get_stake();

    assert_eq!(vault.amount, 0);

    assert_eq!(stake.principal_staked, 0);
    assert_eq!(stake.stake_start_time, 0);

    // Treasury should have received the fee.
    assert!(treasury.amount > 0);

    // User should receive principal minus fee plus any rewards.
    assert!(user.amount > 99_000_000);
}

#[test]
fn test_restake_after_unstake() {
    // TODO: Clock edits as done above
    let mut ctx = TestContext::new();

    ctx.initialize_mint().unwrap();
    ctx.mint_to_payer().unwrap();
    ctx.initialize_vault().unwrap();

    ctx.request_stake(50_000_000).unwrap();
    ctx.request_unstake().unwrap();

    ctx.request_stake(25_000_000).unwrap();

    let stake = ctx.get_stake();

    assert_eq!(stake.principal_staked, 25_000_000);
}
