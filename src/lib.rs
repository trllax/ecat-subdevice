#![no_std]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Init,
    PreOp,
    SafeOp,
    Op,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnknownState(pub u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidTransition {
    pub from: State,
    pub to: State,
}


impl State {
    pub fn from_raw(raw: u8) -> Result<State, UnknownState> {
        match raw & 0x0F {
            0x01 => Ok(State::Init),
            0x02 => Ok(State::PreOp),
            0x04 => Ok(State::SafeOp),
            0x08 => Ok(State::Op),
            _ => Err(UnknownState(raw)),
        }
    }

    pub fn to_raw(self) -> u8 {
        match self {
            State::Init => 0x01,
            State::PreOp => 0x02,
            State::SafeOp => 0x04,
            State::Op => 0x08,
        }
    }

    pub fn transition(self, to: State) -> Result<State, InvalidTransition> {
        match (self, to) {
            (State::Init, State::SafeOp) => Err(InvalidTransition { from: (self), to: to }),
            (State::Init, State::Op) => Err(InvalidTransition { from: (self), to: to }),
            (State::PreOp, State::Op) => Err(InvalidTransition { from: (self), to: to }),
            _ => Ok(to),

        }
    }
}



#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_op() {
        assert_eq!(State::from_raw(0x08), Ok(State::Op));
    }

    #[test]
    fn decodes_raw() {
        assert_eq!(State::to_raw(State::PreOp), 0x02);
    }

    #[test]
    fn transition_fail() {
        assert_eq!(State::transition(State::Init, State::Op), Err(InvalidTransition{from: State::Init, to: State::Op}));
    }

    #[test]
    fn transition_pass() {
        assert_eq!(State::transition(State::SafeOp, State::Op), Ok(State::Op));

    }
}
