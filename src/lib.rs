#![no_std]

use crate::{
    AlStatusCode::{InvalidInputConfig, InvalidOutputConfig},
    reg::{AL_CONTROL, AL_STATUS, AL_STATUS_CODE},
};

const SM_OUTPUTS: u16 = 2;
const SM_INPUTS: u16 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Init,
    PreOp,
    SafeOp,
    Op,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum AlStatusCode {
    InvalidStateChange = 0x0011,
    UnknownState = 0x0012,
    InvalidOutputConfig = 0x001D,
    InvalidInputConfig = 0x001E,
}

mod reg {
    pub const AL_CONTROL: u16 = 0x0120;
    pub const AL_STATUS: u16 = 0x0130;
    pub const AL_STATUS_CODE: u16 = 0x0134;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncManager {
    pub start: u16,
    pub len: u16,
    pub enabled: bool,
}

impl SyncManager {
    pub fn from_bytes(raw: [u8; 8]) -> Self {
        let start = u16::from_le_bytes([raw[0], raw[1]]);
        let len = u16::from_le_bytes([raw[2], raw[3]]);
        let enabled = raw[6] & 0x01 == 0x01;
        SyncManager {
            start,
            len,
            enabled,
        }
    }
}

pub struct SubDevice<E> {
    esc: E,
    state: State,
    error: bool,
    output_len: u16, // bytes we receive from the master
    input_len: u16,  // bytes we send to the master
    input_addr: u16,
    output_addr: u16,
}
impl<E: Esc> SubDevice<E> {
    pub fn new(esc: E, output_len: u16, input_len: u16) -> Self {
        Self {
            esc,
            state: State::Init,
            error: false,
            output_len,
            input_len,
            input_addr: 0,
            output_addr: 0,
        }
    }

    pub async fn step(&mut self) -> Result<(), E::Error> {
        let mut buf = [0u8; 2];
        self.esc.read(AL_CONTROL, &mut buf).await?;
        let ack = buf[0] & 0x10 != 0;
        if self.error && !ack {
            return Ok(());
        }

        let requested = match State::from_raw(buf[0]) {
            Ok(state) => state,
            Err(_) => return self.refuse(AlStatusCode::UnknownState).await,
        };

        match self.state.transition(requested) {
            Ok(next) => {
                if self.state == State::PreOp && next == State::SafeOp {
                    let outputs = self.read_sm(SM_OUTPUTS).await?;
                    if !outputs.enabled || outputs.len != self.output_len {
                        return self.refuse(InvalidOutputConfig).await;
                    }
                    self.output_addr = outputs.start;
                    let inputs = self.read_sm(SM_INPUTS).await?;
                    if !inputs.enabled || inputs.len != self.input_len {
                        return self.refuse(InvalidInputConfig).await;
                    }
                    self.input_addr = inputs.start;
                }
                self.state = next;
                self.error = false;
                self.esc.write(AL_STATUS_CODE, &[0u8]).await?;
                self.esc.write(AL_STATUS, &[next.to_raw(), 0]).await?;
            }
            Err(_) => {
                self.refuse(AlStatusCode::InvalidStateChange).await?;
            }
        }

        Ok(())
    }

    async fn refuse(&mut self, code: AlStatusCode) -> Result<(), E::Error> {
        self.error = true;
        self.esc
            .write(AL_STATUS_CODE, &(code as u16).to_le_bytes())
            .await?;
        let status = self.state.to_raw() | 0x10;
        self.esc.write(AL_STATUS, &[status, 0]).await?;
        Ok(())
    }

    async fn read_sm(&mut self, n: u16) -> Result<SyncManager, E::Error> {
        let mut buf = [0u8; 8];
        let addr = 0x0800 + 8 * n;
        self.esc.read(addr, &mut buf).await?;
        Ok(SyncManager::from_bytes(buf))
    }
    pub async fn write_inputs(&mut self, data: &[u8]) -> Result<bool, E::Error> {
        match self.state {
            State::Init | State::PreOp => return Ok(false),
            _ => {
                self.esc.write(self.input_addr, data).await?;
                return Ok(true);
            }
        }
    }

    pub async fn read_outputs(&mut self, buf: &mut [u8]) -> Result<bool, E::Error> {
        match self.state {
            State::Op => {
                self.esc.read(self.output_addr, buf).await?;
                return Ok(true);
            }
            _ => return Ok(false),
        }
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

    fn fake_device() -> SubDevice<FakeEsc> {
        let mut dev = SubDevice::new(FakeEsc { mem: [0; 0x2000] }, 4, 6);
        dev.esc.mem[0x0810..0x0818]
            .copy_from_slice(&[0x00, 0x11, 0x04, 0x00, 0x64, 0x00, 0x01, 0x00]);
        dev.esc.mem[0x0818..0x0820]
            .copy_from_slice(&[0x00, 0x14, 0x06, 0x00, 0x20, 0x00, 0x01, 0x00]);
        dev
    }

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

    #[test]
    fn goes_to_preop() {
        let mut dev = fake_device();
        dev.esc.mem[0x0120] = 0x02; // master asks for Pre-Op

        block_on(dev.step()).unwrap();

        assert_eq!(dev.state, State::PreOp);
        assert_eq!(dev.esc.mem[0x0130], 0x02); // we answered
    }

    #[test]
    fn refuses_to_skip_safeop() {
        let mut dev = fake_device();
        dev.state = State::PreOp;
        dev.esc.mem[0x0120] = 0x08; // master asks for Op

        block_on(dev.step()).unwrap();

        assert_eq!(dev.state, State::PreOp); // we didn't move
        assert_eq!(dev.esc.mem[0x0130], 0x12); // Pre-Op + error flag
        assert_eq!(dev.esc.mem[0x0134], 0x11); // why
    }

    #[test]
    fn refuses_unknown_state() {
        let mut dev = fake_device();
        dev.esc.mem[0x0120] = 0x07; // not a real state

        block_on(dev.step()).unwrap();

        assert_eq!(dev.state, State::Init);
        assert_eq!(dev.esc.mem[0x0130], 0x11); // Init + error flag
        assert_eq!(dev.esc.mem[0x0134], 0x12); // unknown state
    }

    #[test]
    fn waits_for_error_ack() {
        let mut dev = fake_device();
        dev.state = State::PreOp;

        dev.esc.mem[0x0120] = 0x08; // skips Safe-Op: refused
        block_on(dev.step()).unwrap();
        assert_eq!(dev.esc.mem[0x0130], 0x12);

        dev.esc.mem[0x0120] = 0x04; // legal move, but no acknowledge
        block_on(dev.step()).unwrap();
        assert_eq!(dev.state, State::PreOp);

        dev.esc.mem[0x0120] = 0x14; // same move, with acknowledge
        block_on(dev.step()).unwrap();
        assert_eq!(dev.state, State::SafeOp);
        assert_eq!(dev.esc.mem[0x0130], 0x04);
        assert_eq!(dev.esc.mem[0x0134], 0x00); // reason cleared
    }

    #[test]
    fn decodes_sync_manager() {
        let raw = [0x00, 0x11, 0x04, 0x00, 0x64, 0x00, 0x01, 0x00];
        assert_eq!(
            SyncManager::from_bytes(raw),
            SyncManager {
                start: 0x1100,
                len: 4,
                enabled: true
            }
        );
    }

    #[test]
    fn reads_sync_managers() {
        let mut dev = fake_device();
        dev.esc.mem[0x0810..0x0818]
            .copy_from_slice(&[0x00, 0x11, 0x04, 0x00, 0x64, 0x00, 0x01, 0x00]);
        dev.esc.mem[0x0818..0x0820]
            .copy_from_slice(&[0x00, 0x14, 0x06, 0x00, 0x20, 0x00, 0x01, 0x00]);

        let outputs = block_on(dev.read_sm(SM_OUTPUTS)).unwrap();
        let inputs = block_on(dev.read_sm(SM_INPUTS)).unwrap();

        assert_eq!(
            outputs,
            SyncManager {
                start: 0x1100,
                len: 4,
                enabled: true
            }
        );
        assert_eq!(
            inputs,
            SyncManager {
                start: 0x1400,
                len: 6,
                enabled: true
            }
        );
    }

    #[test]
    fn refuses_wrong_output_length() {
        let mut dev = fake_device();
        dev.state = State::PreOp;
        dev.esc.mem[0x0812] = 5; // master thinks outputs are 5 bytes
        dev.esc.mem[0x0120] = 0x04; // asks for Safe-Op

        block_on(dev.step()).unwrap();

        assert_eq!(dev.state, State::PreOp);
        assert_eq!(dev.esc.mem[0x0130], 0x12);
        assert_eq!(dev.esc.mem[0x0134], 0x1D);
    }

    #[test]
    fn sends_inputs_in_safeop() {
        let mut dev = fake_device();
        dev.state = State::PreOp;
        let reading = [1, 2, 3, 4, 5, 6];

        // too early: nothing should be sent
        assert_eq!(block_on(dev.write_inputs(&reading)), Ok(false));

        dev.esc.mem[0x0120] = 0x04; // master asks for Safe-Op
        block_on(dev.step()).unwrap();

        assert_eq!(block_on(dev.write_inputs(&reading)), Ok(true));
        assert_eq!(dev.esc.mem[0x1400..0x1406], reading);
    }

    #[test]
    fn reads_outputs_in_op() {
        let mut dev = fake_device();
        dev.state = State::PreOp;
        dev.esc.mem[0x1100..0x1104].copy_from_slice(&[1, 2, 3, 4]); // master's command
        let mut buf = [0u8; 4];

        dev.esc.mem[0x0120] = 0x04; // master asks for Safe-Op
        block_on(dev.step()).unwrap();

        // too early: outputs don't count yet
        assert_eq!(block_on(dev.read_outputs(&mut buf)), Ok(false));
        assert_eq!(buf, [0, 0, 0, 0]);

        dev.esc.mem[0x0120] = 0x08; // master asks for Op
        block_on(dev.step()).unwrap();

        assert_eq!(block_on(dev.read_outputs(&mut buf)), Ok(true));
        assert_eq!(buf, [1, 2, 3, 4]);
    }
}
