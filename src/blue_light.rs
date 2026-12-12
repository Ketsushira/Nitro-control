use std::process::{Child, Command};

/// Owns the wlsunset process while Nitro Control's temporary filter is active.
#[derive(Default)]
pub struct BlueLightController {
    process: Option<Child>,
}

impl BlueLightController {
    pub fn set(&mut self, temperature: Option<u16>, output: &str) -> Result<(), String> {
        self.stop();
        let Some(temperature) = temperature else {
            return Ok(());
        };

        let temperature = temperature.to_string();
        let process = Command::new("wlsunset")
            .args([
                "-o",
                output,
                "-t",
                &temperature,
                "-T",
                &temperature,
                "-l",
                "0",
                "-L",
                "0",
            ])
            .spawn()
            .map_err(|error| format!("Не удалось запустить wlsunset: {error}"))?;
        self.process = Some(process);
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(mut process) = self.process.take() {
            let _ = process.kill();
            let _ = process.wait();
        }
    }
}

impl Drop for BlueLightController {
    fn drop(&mut self) {
        self.stop();
    }
}
