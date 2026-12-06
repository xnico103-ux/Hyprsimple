//! Lancement de commandes externes avec délai maximal : un outil bloqué (`nvidia-smi`, `pactl`,
//! `systemctl`…) ne doit jamais figer le composant qui l'interroge.
use std::io::{self, Read};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Attend la fin de `child` au plus `timeout` ; le tue au-delà.
fn wait_deadline(child: &mut Child, timeout: Duration) -> io::Result<ExitStatus> {
    let deadline = Instant::now() + timeout;
    let mut nap = Duration::from_millis(5);
    loop {
        if let Some(s) = child.try_wait()? {
            return Ok(s);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "commande trop lente, interrompue",
            ));
        }
        thread::sleep(nap);
        nap = (nap * 2).min(Duration::from_millis(50));
    }
}

/// Équivalent de `Command::output` borné dans le temps (entrée standard fermée).
pub fn output(cmd: &mut Command, timeout: Duration) -> io::Result<Output> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // Lecture en parallèle : une sortie volumineuse ne bloque pas la commande.
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let t_out = thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(o) = out.as_mut() {
            let _ = o.read_to_end(&mut v);
        }
        v
    });
    let t_err = thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(e) = err.as_mut() {
            let _ = e.read_to_end(&mut v);
        }
        v
    });
    let status = wait_deadline(&mut child, timeout)?;
    Ok(Output {
        status,
        stdout: t_out.join().unwrap_or_default(),
        stderr: t_err.join().unwrap_or_default(),
    })
}

/// Équivalent de `Command::status` borné dans le temps (aucune entrée ni sortie).
pub fn status(cmd: &mut Command, timeout: Duration) -> io::Result<ExitStatus> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    wait_deadline(&mut child, timeout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_captured() {
        let o = output(Command::new("echo").arg("salut"), Duration::from_secs(2)).unwrap();
        assert!(o.status.success());
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "salut");
    }

    #[test]
    fn hung_command_is_killed() {
        let t = Instant::now();
        let r = output(Command::new("sleep").arg("30"), Duration::from_millis(200));
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(t.elapsed() < Duration::from_secs(2));
        let r = status(Command::new("sleep").arg("30"), Duration::from_millis(200));
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn missing_command_is_an_error() {
        assert!(status(
            &mut Command::new("hs-inexistant-xyz"),
            Duration::from_secs(1)
        )
        .is_err());
    }
}
