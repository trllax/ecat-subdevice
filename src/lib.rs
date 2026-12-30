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

#[allow(async_fn_in_trait)]
pub trait Esc {
    type Error;
    async fn read(&mut self, addr: u16, buf: &mut [u8]) -> Result<(), Self::Error>;
    async fn write(&mut self, addr: u16, data: &[u8]) -> Result<(), Self::Error>;
}

pub struct SubDevice<E> {
    esc: E,
    state: State,
}
impl<E: Esc> SubDevice<E> {
    pub fn new(esc: E) -> Self {
        Self {
            esc,
            state: State::Init,
        }
    }

    pub async fn step(&mut self) -> Result<(), E::Error> {
        let mut buf = [0u8; 2];
        self.esc.read(0x0120, &mut buf).await?;

        let requested = match State::from_raw(buf[0]) {
            Ok(state) => state,
            Err(_) => return self.refuse(0x0012).await,
        };

        match self.state.transition(requested) {
            Ok(next) => {
                self.state = next;
                self.esc.write(0x0130, &[next.to_raw(), 0]).await?;
            }
            Err(_) => {
                self.refuse(0x011).await?;
            }
        }

        Ok(())
    }

    async fn refuse(&mut self, code: u16) -> Result<(), E::Error> {
        self.esc.write(0x0134, &code.to_le_bytes()).await;
        let status = self.state.to_raw() | 0x10;
        self.esc.write(0x0130, &[status, 0]).await?;
        Ok(())
    }

    pub async fn run(&mut self) -> Result<(), E::Error> {
        loop {
            self.step().await?;
        }
    }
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
            (State::Init, State::SafeOp) | (State::Init, State::Op) | (State::PreOp, State::Op) => {
                Err(InvalidTransition { from: (self), to })
            }
            _ => Ok(to),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embassy_futures::block_on;

    #[test]
    fn decodes_op() {
        assert_eq!(State::from_raw(0x08), Ok(State::Op));
        assert_eq!(State::from_raw(0x12), Ok(State::PreOp));
    }

    #[test]
    fn decodes_raw() {
        assert_eq!(State::PreOp.to_raw(), 0x02);
    }

    #[test]
    fn transition_fail() {
        assert_eq!(
            State::transition(State::Init, State::Op),
            Err(InvalidTransition {
                from: State::Init,
                to: State::Op
            })
        );
    }

    #[test]
    fn transition_pass() {
        assert_eq!(State::transition(State::SafeOp, State::Op), Ok(State::Op));
    }

    struct FakeEsc {
        mem: [u8; 0x2000],
    }

    impl Esc for FakeEsc {
        type Error = core::convert::Infallible; // "this can't fail"

        async fn read(&mut self, addr: u16, buf: &mut [u8]) -> Result<(), Self::Error> {
            let start = addr as usize;
            buf.copy_from_slice(&self.mem[start..start + buf.len()]);
            Ok(())
        }

        async fn write(&mut self, addr: u16, data: &[u8]) -> Result<(), Self::Error> {
            let start = addr as usize;
            self.mem[start..start + data.len()].copy_from_slice(data);
            Ok(())
        }
    }

    #[test]
    fn goes_to_preop() {
        let mut dev = SubDevice::new(FakeEsc { mem: [0; 0x2000] });
        dev.esc.mem[0x0120] = 0x02; // master asks for Pre-Op

        block_on(dev.step()).unwrap();

        assert_eq!(dev.state, State::PreOp);
        assert_eq!(dev.esc.mem[0x0130], 0x02); // we answered
    }

    #[test]
    fn refuses_to_skip_safeop() {
        let mut dev = SubDevice::new(FakeEsc { mem: [0; 0x2000] });
        dev.state = State::PreOp;
        dev.esc.mem[0x0120] = 0x08; // master asks for Op

        block_on(dev.step()).unwrap();

        assert_eq!(dev.state, State::PreOp); // we didn't move
        assert_eq!(dev.esc.mem[0x0130], 0x12); // Pre-Op + error flag
        assert_eq!(dev.esc.mem[0x0134], 0x11); // why
    }

    #[test]
    fn refuses_unknown_state() {
        let mut dev = SubDevice::new(FakeEsc { mem: [0; 0x2000] });
        dev.esc.mem[0x0120] = 0x07; // not a real state

        block_on(dev.step()).unwrap();

        assert_eq!(dev.state, State::Init);
        assert_eq!(dev.esc.mem[0x0130], 0x11); // Init + error flag
        assert_eq!(dev.esc.mem[0x0134], 0x12); // unknown state
    }
}
