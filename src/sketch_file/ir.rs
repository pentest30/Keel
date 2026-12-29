//! The compiled form of a sketch: names resolved to slots, types checked.
//!
//! Every value fits in one byte (docs/superpowers/plans/2026-12-19-declarative-sketches-m1.md,
//! "The state layout"): a bool is 0 or 1, an enum or a phase its value's index, an index its
//! position from 0, a set a bitmask, an ordinal its rank, and `T?` is 0 for `none`, else
//! 1 + the value.

use super::Ty;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cmp {
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CExpr {
    Const(u8),
    /// The value of a hole in the design.
    Hole(usize),
    /// A slot of the state.
    Slot(usize),
    /// An array: its first slot, and the index.
    Arr(usize, Box<CExpr>),
    /// A local of the current run.
    Local(usize),
    /// A `let` of the current step or action.
    Let(usize),
    /// A variable bound by `for`, a quantifier or a comprehension: its depth.
    Bound(usize),
    SelfIdx,
    Derived(usize),
    Not(Box<CExpr>),
    And(Box<CExpr>, Box<CExpr>),
    Or(Box<CExpr>, Box<CExpr>),
    Implies(Box<CExpr>, Box<CExpr>),
    Cond(Box<CExpr>, Box<CExpr>, Box<CExpr>),
    Eq(Box<CExpr>, Box<CExpr>),
    Ne(Box<CExpr>, Box<CExpr>),
    /// Ordinal comparisons, on ranks.
    Cmp(Cmp, Box<CExpr>, Box<CExpr>),
    /// The value of a `T?`: an error when it is `none`. The field (an entry of
    /// `Program::paths`) and the column are for the message.
    Unwrap(Box<CExpr>, usize, usize),
    /// A value as a `T?`.
    Wrap(Box<CExpr>),
    In(Box<CExpr>, Box<CExpr>),
    Union(Box<CExpr>, Box<CExpr>),
    Diff(Box<CExpr>, Box<CExpr>),
    SetLit(Vec<CExpr>),
    Comp {
        index: usize,
        body: Box<CExpr>,
    },
    Quant {
        all: bool,
        index: usize,
        body: Box<CExpr>,
    },
    Running(RunAt),
    AtFirst(RunAt),
    /// The run is at this position (1 + the item's number in its program).
    At(RunAt, u8),
    New,
    // Libraries (`super::compile::library`). Linking a design replaces the four forms that
    // name something of the problem or of the design; the evaluator reads the others.
    /// One more, for a counter that stops at 2.
    More(Box<CExpr>),
    /// A number: compared, summed and displayed, never stored.
    Num(Box<NExpr>),
    NumCmp(Cmp, Box<NExpr>, Box<NExpr>),
    /// A value above those of these ordinal slots.
    NewOf(Vec<OrdSlot>),
    /// The same, by the variable and the index it is assigned to (before linking).
    NewIn(usize, Box<CExpr>),
    /// A constant compared with `==` only: its number, and the index (before linking).
    Key(usize, Box<CExpr>),
    /// A derived value of one index (before linking).
    DerivedAt(usize, Box<CExpr>),
    /// Whether the variant being named makes no write (before linking).
    NothingDone,
}

/// A number: a constant of the problem, or a sum of them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum NExpr {
    Const(i64),
    /// A constant of the problem, and its index when it has one (before linking).
    Param(usize, Option<CExpr>),
    /// The number a derived value stands for (before linking).
    Derived(CExpr),
    Add(Box<NExpr>, Box<NExpr>),
    Sub(Box<NExpr>, Box<NExpr>),
    /// The number when the condition holds, else 0.
    If(CExpr, Box<NExpr>),
    /// Over every index (before linking).
    Sum(Box<NExpr>),
}

/// A run instance: the run, and its index when it has `per`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RunAt {
    pub run: usize,
    pub arg: Option<Box<CExpr>>,
}

/// What a statement assigns.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Target {
    Slot(usize),
    Local(usize),
    /// An array element, or every element of a set of indices.
    Arr {
        base: usize,
        index: CExpr,
        by_set: bool,
    },
    /// A phase: assigning it starts and stops the runs bound to it.
    Phase {
        phase: usize,
        index: CExpr,
        by_set: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CStmt {
    Let(usize, CExpr),
    Set(Target, CExpr),
    If(CExpr, Box<CStmt>),
    Start(RunAt),
    Stop(RunAt),
    /// A named list of statements, with its index (libraries, before linking).
    Call(usize, CExpr),
    /// Statements under one condition (libraries).
    Block(Vec<CStmt>),
}

/// Displayed text.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CTemplate(pub Vec<CPiece>);

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CPiece {
    Text(String),
    /// A value, displayed as its type says.
    Value(CExpr, Ty),
    /// Text chosen by conditions.
    Str(CStr),
    /// The title of the current run.
    RunTitle,
    /// A parameter's value (report texts).
    Param(usize),
    /// The number of an index, from 1 (an index's `show`).
    Number,
    For {
        index: usize,
        cond: Option<CExpr>,
        item: CTemplate,
        sep: CTemplate,
        empty: Option<CTemplate>,
    },
    /// Words the engine gives when it names a deduced step (libraries, before linking).
    Given(Given),
}

/// What the text of a deduced step can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Given {
    /// The label of the outcome that fails.
    Label,
    /// The writes made, and those that are not.
    Done,
    Lost,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CStr {
    Lit(CTemplate),
    Cond(CExpr, Box<CStr>, Box<CStr>),
}

/// A `cases` entry; a step with a single label has one case without `when`.
#[derive(Clone, Debug)]
pub(crate) struct Case {
    pub when: Option<CExpr>,
    pub act: Vec<CStmt>,
    pub label: CTemplate,
    /// What the step shows from outside, read with the label: the templates of a replay's
    /// map (`sketch_replay`), none otherwise.
    pub seen: Vec<CTemplate>,
}

/// What a step or an action does: its `do`, then the first case that holds.
#[derive(Clone, Debug)]
pub(crate) struct Body {
    pub act: Vec<CStmt>,
    pub cases: Vec<Case>,
    /// How many `let`s the body and its cases bind.
    pub lets: usize,
}

#[derive(Clone, Debug)]
pub(crate) enum Item {
    Step {
        kind: usize,
        cond: Option<CExpr>,
        body: Body,
    },
    EndIf(CExpr),
}

#[derive(Clone, Debug)]
pub(crate) struct Run {
    pub name: String,
    pub per: Option<usize>,
    /// The phase and value the run is bound to.
    pub phase: Option<(usize, u8)>,
    pub title: CTemplate,
    pub steady: bool,
    pub locals: Vec<(String, Ty)>,
    pub items: Vec<Item>,
    pub end: Vec<CStmt>,
    pub end_lets: usize,
    /// The position slot of instance 0; an instance is the position, then the locals.
    pub base: usize,
}

impl Run {
    pub fn stride(&self) -> usize {
        1 + self.locals.len()
    }

    /// The position slot of the instance serving `index` (0 for a unique run).
    pub fn slot(&self, index: usize) -> usize {
        self.base + index * self.stride()
    }
}

/// Who takes a transition, as written in `actor`.
#[derive(Clone, Debug)]
pub(crate) enum ActorAt {
    Actor(usize, Option<CExpr>),
    Run(RunAt),
}

#[derive(Clone, Debug)]
pub(crate) struct Action {
    pub kind: usize,
    /// The index the action goes through, when it has `for`.
    pub index: Option<usize>,
    pub actor: ActorAt,
    pub steady: bool,
    pub lowest: bool,
    pub guard: CExpr,
    pub body: Body,
}

#[derive(Clone, Debug)]
pub(crate) enum ActionItem {
    One(Action),
    /// `{for, actions}`: for each index, each action. The actions read the index as bound
    /// variable 0.
    Group {
        index: usize,
        actions: Vec<Action>,
    },
    /// The run starts and takes its first step in one transition.
    Spawn {
        run: usize,
        guard: CExpr,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct Fault {
    pub kind: usize,
    pub budget: u8,
    /// The slot that counts the faults taken.
    pub slot: usize,
    pub actions: Vec<ActionItem>,
}

/// The rule a hypothesis sets when it is assumed. Only one rule exists in M1; a rule a
/// later milestone adds (spec section 12) is another variant.
#[derive(Clone, Debug)]
pub(crate) enum Rule {
    /// The run takes no step (or none of `steps`) while the condition holds.
    Blocks {
        run: usize,
        steps: Option<Vec<u8>>,
        cond: CExpr,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct Hypothesis {
    pub key: String,
    pub statement: String,
    pub rule: Rule,
    pub implies: Vec<usize>,
}

#[derive(Clone, Debug)]
pub(crate) enum PropKind {
    Always(CExpr),
    Converge {
        holds: CExpr,
        // Sorts wrong ends into kinds for `--every-end` (after M1).
        #[allow(dead_code)]
        ends_by: Vec<(String, CExpr, Ty)>,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct Property {
    pub name: String,
    pub kind: PropKind,
    /// The optional actors without which the property is not checked.
    pub needs: Vec<usize>,
}

/// An ordinal slot of the state, renumbered after each step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OrdSlot {
    pub slot: usize,
    /// A `T?`: 0 is `none`, which takes no part in the renumbering.
    pub opt: bool,
}

/// Everything the interpreter reads.
#[derive(Clone, Debug, Default)]
pub(crate) struct Program {
    pub slots: usize,
    /// The first slot of each phase variable.
    pub phase_base: Vec<usize>,
    pub ords: Vec<OrdSlot>,
    /// What each slot holds, by its declaration's name: a state class can attach to a
    /// declaration later (spec section 12) without changing the layout.
    pub owner: Vec<String>,
    /// For a slot that belongs to one index (an array element, a phase, a run serving
    /// it): the index and its position. Slots past the parameter's value stay unused.
    pub index_of: Vec<Option<(usize, usize)>>,
    /// For a slot that holds a set: the index the set ranges over.
    pub set_of: Vec<Option<usize>>,
    /// The field paths of the strings that can fail at run time, for error messages.
    pub paths: Vec<String>,
    pub index_show: Vec<CTemplate>,
    pub actor_titles: Vec<CTemplate>,
    pub runs: Vec<Run>,
    pub actions: Vec<ActionItem>,
    pub faults: Vec<Fault>,
    pub hypotheses: Vec<Hypothesis>,
    pub derived: Vec<CExpr>,
    pub properties: Vec<Property>,
    pub describe: CTemplate,
    pub report_size: CTemplate,
    /// Kinds of step: key and text, in file order.
    pub kinds: Vec<(String, String)>,
    /// The kinds that are steps of runs: the run, and the item.
    pub kind_runs: Vec<Option<usize>>,
}
