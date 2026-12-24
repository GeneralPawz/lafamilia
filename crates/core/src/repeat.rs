//! How something repeats, as the apps see it.

use lafamilia_model::Repeat;

/// A repeat rule, the model's [`Repeat`] for the bindings. `on` lists ISO
/// weekdays, 1 Monday to 7 Sunday.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum RepeatRule {
    Never,
    Days { every: u32 },
    Weeks { every: u32, on: Vec<u8> },
    Months { every: u32 },
    MonthsWeekday { every: u32 },
    Years { every: u32 },
    AfterDone { days: u32 },
}

impl From<Repeat> for RepeatRule {
    fn from(repeat: Repeat) -> Self {
        match repeat {
            Repeat::Never => Self::Never,
            Repeat::Days { every } => Self::Days { every },
            Repeat::Weeks { every, on } => Self::Weeks { every, on },
            Repeat::Months { every } => Self::Months { every },
            Repeat::MonthsWeekday { every } => Self::MonthsWeekday { every },
            Repeat::Years { every } => Self::Years { every },
            Repeat::AfterDone { days } => Self::AfterDone { days },
        }
    }
}

impl From<RepeatRule> for Repeat {
    fn from(rule: RepeatRule) -> Self {
        match rule {
            RepeatRule::Never => Self::Never,
            RepeatRule::Days { every } => Self::Days { every },
            RepeatRule::Weeks { every, on } => Self::Weeks { every, on },
            RepeatRule::Months { every } => Self::Months { every },
            RepeatRule::MonthsWeekday { every } => Self::MonthsWeekday { every },
            RepeatRule::Years { every } => Self::Years { every },
            RepeatRule::AfterDone { days } => Self::AfterDone { days },
        }
    }
}
