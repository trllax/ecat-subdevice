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

impl State {
}



#[cfg(test)]
mod tests {
    use super::*;

}
