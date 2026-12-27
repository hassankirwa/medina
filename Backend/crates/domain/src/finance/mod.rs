//! Finance sub-ledger rules (plan `finance`; BD-33, BD-53, BD-54): money in whole cents and
//! the journal entry a document posts.

pub mod bill;
pub mod collections;
pub mod credit_control;
pub mod credit_note;
pub mod daily_close;
pub mod entry;
pub mod invoice;
pub mod money;
pub mod payment_accounts;
pub mod payment_checker;
pub mod payment_run;
pub mod refund;
pub mod settings;
pub mod take_payment;
pub mod vat_class;
pub mod vat_relief;
pub mod write_off;
