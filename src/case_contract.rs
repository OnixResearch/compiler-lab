use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    #[serde(default = "true_precondition")]
    pub precondition: String,
    pub predicate: String,
    #[serde(default)]
    pub proof: Vec<Tactic>,
}

fn true_precondition() -> String {
    "\\x y:int64. T".into()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tactic", rename_all = "snake_case", deny_unknown_fields)]
pub enum Tactic {
    Rewrite {
        rules: Vec<String>,
    },
    AsmRewrite {
        rules: Vec<String>,
    },
    Simp {
        rules: Vec<String>,
    },
    AsmSimp {
        rules: Vec<String>,
    },
    Meson {
        rules: Vec<String>,
    },
    AsmMeson {
        rules: Vec<String>,
    },
    WordBitwise,
    WordArithmetic,
    Arithmetic,
    AsmArithmetic,
    Reduce,
    Gen,
    Strip,
    Conj,
    Induct,
    Cases {
        term: String,
    },
    /// Discharge one concrete containment obligation over the model ranges.
    Contained,
    /// Discharge every concrete memory-access containment obligation.
    DischargeMemoryInbounds,
}
