//! `server/src/pet/petBrain.ts`: the server-only pet brain — a behaviour tree plus blackboard.
//! The TypeScript ran it through mistreevous; the tree is one priority selector over six
//! sequences of conditions and one action, so it is written out here node for node and makes
//! the same decision for every blackboard (`pet_brain` tests enumerate all 256).
//!
//! ```text
//! root { selector {
//!   sequence { condition [Threatened]                      action [Flee]  }
//!   sequence { condition [CanChase]                        action [Chase] }
//!   sequence { condition [WantsCoffee] condition [CanDrink] action [Drink] }
//!   sequence { condition [WantsTalk]   condition [CanTalk]  action [Talk]  }
//!   sequence { condition [WantsToRest] condition [CanRest]  action [Sit]   }
//!   action [Wander]
//! } }
//! ```

use crate::types::PetAction;

/// `PetBlackboard`: the pet's drives (rolled by the caller) plus the world's affordances.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PetBlackboard {
    pub wants_to_rest: bool,
    /// Fancies a bowl or a fountain (the name is the original's).
    pub wants_coffee: bool,
    pub wants_talk: bool,
    pub can_rest: bool,
    pub can_chase: bool,
    pub threatened: bool,
    pub can_drink: bool,
    pub can_talk: bool,
}

/// A node of the tree: a condition on the blackboard, or an action that succeeds.
#[derive(Clone, Copy, Debug)]
enum Node {
    Condition(fn(&PetBlackboard) -> bool),
    Action(PetAction),
}

/// One child of the root selector: a sequence (or the bare fallback action).
const TREE: [&[Node]; 6] = [
    &[Node::Condition(|b| b.threatened), Node::Action(PetAction::Flee)],
    &[Node::Condition(|b| b.can_chase), Node::Action(PetAction::Chase)],
    &[
        Node::Condition(|b| b.wants_coffee),
        Node::Condition(|b| b.can_drink),
        Node::Action(PetAction::Drink),
    ],
    &[
        Node::Condition(|b| b.wants_talk),
        Node::Condition(|b| b.can_talk),
        Node::Action(PetAction::Talk),
    ],
    &[
        Node::Condition(|b| b.wants_to_rest),
        Node::Condition(|b| b.can_rest),
        Node::Action(PetAction::Sit),
    ],
    &[Node::Action(PetAction::Wander)],
];

/// `PetBrain`: evaluated from the root on every decision (`tree.reset()` then one `step()`).
#[derive(Clone, Debug, Default)]
pub struct PetBrain {
    /// The blackboard's `action` slot, kept like the original's.
    action: Option<PetAction>,
}

impl PetBrain {
    pub fn new() -> PetBrain {
        PetBrain::default()
    }

    /// `decide`: a selector succeeds on its first succeeding child; a sequence fails on its first
    /// failing condition. Every action succeeds, so the first sequence whose conditions all hold
    /// decides — and the last child always does.
    pub fn decide(&mut self, input: PetBlackboard) -> PetAction {
        self.action = Some(PetAction::Wander);
        'children: for seq in TREE {
            for node in seq {
                match node {
                    Node::Condition(c) => {
                        if !c(&input) {
                            continue 'children;
                        }
                    }
                    Node::Action(a) => {
                        self.action = Some(*a);
                        break 'children;
                    }
                }
            }
        }
        self.action.unwrap_or(PetAction::Wander)
    }
}
