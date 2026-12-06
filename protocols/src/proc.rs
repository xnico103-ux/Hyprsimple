//! Lancement de commandes externes avec délai maximal : un outil bloqué (`nvidia-smi`, `pactl`,
//! `systemctl`…) ne doit jamais figer le composant qui l'interroge.
use std::io::{self, Read};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Place la commande dans son propre groupe de processus : en cas de dépassement, on tue tout
/// le groupe (la commande et ses descendants), pas seulement le processus direct.
fn own_group(cmd: &mut Command) -> &mut Command {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0)
}

fn kill_group(child: &mut Child) {
    if let Ok(pid) = i32::try_from(child.id()) {
        // SAFETY: signal envoyé au groupe que nous venons de créer (pgid = pid de l'enfant).
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
    let _ = child.kill(); // au cas où le groupe n'existerait plus
}

/// Attend la fin de `child` au plus `timeout` ; tue son groupe au-delà.
fn wait_deadline(child: &mut Child, timeout: Duration) -> io::Result<ExitStatus> {
    let deadline = Instant::now() + timeout;
    let mut nap = Duration::from_millis(5);
    loop {
        if let Some(s) = child.try_wait()? {
            return Ok(s);
        }
        if Instant::now() >= deadline {
            kill_group(child);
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

/// Après la fin de la commande, un descendant peut garder les tubes ouverts : on n'attend pas
/// plus que ce délai les dernières données.
const PIPE_GRACE: Duration = Duration::from_millis(300);

/// Lecteur de tube : accumule par morceaux dans un tampon partagé, pour qu'on puisse récupérer
/// ce qui est déjà arrivé même si un descendant garde le tube ouvert.
struct Reader {
    buf: Arc<Mutex<Vec<u8>>>,
    done: Receiver<()>,
}

fn reader(mut r: impl Read + Send + 'static) -> Reader {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let (tx, done) = channel();
    let shared = buf.clone();
    thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        while let Ok(n) = r.read(&mut chunk) {
            if n == 0 {
                break;
            }
            shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend_from_slice(&chunk[..n]);
        }
        let _ = tx.send(());
    });
    Reader { buf, done }
}

/// Équivalent de `Command::output` borné dans le temps (entrée standard fermée). Ni la commande,
/// ni ses descendants, ni la lecture des tubes ne peuvent dépasser `timeout` (+ 300 ms).
pub fn output(cmd: &mut Command, timeout: Duration) -> io::Result<Output> {
    let mut child = own_group(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // Lecture en parallèle : une sortie volumineuse ne bloque pas la commande.
    let out = child.stdout.take().map(reader);
    let err = child.stderr.take().map(reader);
    let status = wait_deadline(&mut child, timeout)?;
    let grab = |r: Option<Reader>| {
        r.map(|r| {
            let _ = r.done.recv_timeout(PIPE_GRACE); // fin du flux, ou abandon après le délai
            std::mem::take(&mut *r.buf.lock().unwrap_or_else(|e| e.into_inner()))
        })
        .unwrap_or_default()
    };
    Ok(Output {
        status,
        stdout: grab(out),
        stderr: grab(err),
    })
}

/// Équivalent de `Command::status` borné dans le temps (aucune entrée ni sortie, donc aucun tube
/// à retenir par un descendant).
pub fn status(cmd: &mut Command, timeout: Duration) -> io::Result<ExitStatus> {
    let mut child = own_group(cmd)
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

    fn alive(pattern: &str) -> bool {
        Command::new("pgrep")
            .args(["-f", pattern])
            .output()
            .is_ok_and(|o| o.status.success())
    }

    #[test]
    fn descendants_are_killed_on_timeout() {
        // Le shell lance un petit-enfant (durée unique pour le reconnaître) puis attend.
        let r = output(
            Command::new("sh").args(["-c", "sleep 31337 & sleep 31337; wait"]),
            Duration::from_millis(300),
        );
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::TimedOut);
        thread::sleep(Duration::from_millis(200));
        assert!(!alive("sleep 31337"), "un descendant a survécu");
    }

    #[test]
    fn pipe_held_by_a_descendant_does_not_block() {
        // Le shell se termine tout de suite mais laisse un descendant tenir les tubes.
        let t = Instant::now();
        let o = output(
            Command::new("sh").args(["-c", "sleep 31338 & echo bonjour"]),
            Duration::from_secs(5),
        )
        .unwrap();
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "bonjour");
        let _ = Command::new("pkill").args(["-f", "sleep 31338"]).status();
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
