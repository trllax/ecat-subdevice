use embedded_hal_async::spi::{Operation, SpiDevice};

const CMD_READ: u8 = 0x03;
const CMD_WRITE: u8 = 0x02;

const ECAT_CSR_DATA: u16 = 0x0300;
const ECAT_CSR_CMD: u16 = 0x0304;
const CSR_BUSY: u32 = 1 << 31;
const CSR_READ: u32 = 1 << 30;

pub struct Lan9252<S> {
    spi: S,
}

impl<S: SpiDevice> Lan9252<S> {
    pub fn new(spi: S) -> Self {
        Self { spi }
    }

    pub async fn read_u32(&mut self, addr: u16) -> Result<u32, S::Error> {
        let [hi, lo] = addr.to_be_bytes();
        let mut buf = [0u8; 4];

        self.spi
            .transaction(&mut [
                Operation::Write(&[CMD_READ, hi, lo]),
                Operation::Read(&mut buf),
            ])
            .await?;
        Ok(u32::from_le_bytes(buf))
    }
    pub async fn write_u32(&mut self, addr: u16, value: u32) -> Result<(), S::Error> {
        let [hi, lo] = addr.to_be_bytes();
        let data = value.to_le_bytes();

        self.spi
            .transaction(&mut [
                Operation::Write(&[CMD_WRITE, hi, lo]),
                Operation::Write(&data),
            ])
            .await?;
        Ok(())
    }

    async fn read_csr(&mut self, addr: u16, size: u8) -> Result<u32, S::Error> {
        let request = CSR_BUSY | CSR_READ | ((size as u32) << 16) | addr as u32;
        self.write_u32(ECAT_CSR_CMD, request).await?;
        while self.read_u32(ECAT_CSR_CMD).await? & CSR_BUSY != 0 {}
        self.read_u32(ECAT_CSR_DATA).await
    }

    async fn write_csr(&mut self, addr: u16, size: u8, data: u32) -> Result<(), S::Error> {
        self.write_u32(ECAT_CSR_DATA, data).await?;
        let request = CSR_BUSY | ((size as u32) << 16) | addr as u32;
        self.write_u32(ECAT_CSR_CMD, request).await?;
        while self.read_u32(ECAT_CSR_CMD).await? & CSR_BUSY != 0 {}
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use embassy_futures::block_on;
    use embedded_hal_mock::eh1::spi::{Mock, Transaction};
    use std::vec;

    #[test]
    fn reads_byte_test() {
        let spi = Mock::new(&[
            Transaction::transaction_start(),
            Transaction::write_vec(vec![0x03, 0x00, 0x64]),
            Transaction::read_vec(vec![0x21, 0x43, 0x65, 0x87]),
            Transaction::transaction_end(),
        ]);
        let mut lan = Lan9252::new(spi);

        assert_eq!(block_on(lan.read_u32(0x0064)).unwrap(), 0x8765_4321);
        lan.spi.done();
    }

    #[test]
    fn write_byte_test() {
        let spi = Mock::new(&[
            Transaction::transaction_start(),
            Transaction::write_vec(vec![0x02, 0x03, 0x04]),
            Transaction::write_vec(vec![0x20, 0x01, 0x02, 0xC0]),
            Transaction::transaction_end(),
        ]);
        let mut lan = Lan9252::new(spi);

        block_on(lan.write_u32(0x0304, 0xC002_0120 as u32)).unwrap();
        lan.spi.done();
    }

    #[test]
    fn reads_csr_after_waiting() {
        let spi = Mock::new(&[
            // the request
            Transaction::transaction_start(),
            Transaction::write_vec(vec![0x02, 0x03, 0x04]),
            Transaction::write_vec(vec![0x20, 0x01, 0x02, 0xC0]),
            Transaction::transaction_end(),
            // done yet? no, bit 31 is set
            Transaction::transaction_start(),
            Transaction::write_vec(vec![0x03, 0x03, 0x04]),
            Transaction::read_vec(vec![0x20, 0x01, 0x02, 0xC0]),
            Transaction::transaction_end(),
            // done yet? yes
            Transaction::transaction_start(),
            Transaction::write_vec(vec![0x03, 0x03, 0x04]),
            Transaction::read_vec(vec![0x20, 0x01, 0x02, 0x40]),
            Transaction::transaction_end(),
            // the answer
            Transaction::transaction_start(),
            Transaction::write_vec(vec![0x03, 0x03, 0x00]),
            Transaction::read_vec(vec![0x02, 0x00, 0x00, 0x00]),
            Transaction::transaction_end(),
        ]);
        let mut lan = Lan9252::new(spi);

        assert_eq!(block_on(lan.read_csr(0x0120, 2)).unwrap(), 0x0002);
        lan.spi.done();
    }

    #[test]
    fn writes_csr_after_waiting() {
        let spi = Mock::new(&[
            // the data
            Transaction::transaction_start(),
            Transaction::write_vec(vec![0x02, 0x03, 0x00]),
            Transaction::write_vec(vec![0x02, 0x00, 0x00, 0x00]),
            Transaction::transaction_end(),
            // the request
            Transaction::transaction_start(),
            Transaction::write_vec(vec![0x02, 0x03, 0x04]),
            Transaction::write_vec(vec![0x30, 0x01, 0x02, 0x80]),
            Transaction::transaction_end(),
            // done yet? no
            Transaction::transaction_start(),
            Transaction::write_vec(vec![0x03, 0x03, 0x04]),
            Transaction::read_vec(vec![0x30, 0x01, 0x02, 0x80]),
            Transaction::transaction_end(),
            // yes
            Transaction::transaction_start(),
            Transaction::write_vec(vec![0x03, 0x03, 0x04]),
            Transaction::read_vec(vec![0x30, 0x01, 0x02, 0x00]),
            Transaction::transaction_end(),
        ]);
        let mut lan = Lan9252::new(spi);

        block_on(lan.write_csr(0x0130, 2, 0x0002)).unwrap();
        lan.spi.done();
    }
}
