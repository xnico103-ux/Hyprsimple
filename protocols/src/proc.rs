//! Lancement de commandes externes avec délai maximal : un outil bloqué (`nvidia-smi`, `pactl`,
//! `systemctl`…) ne doit jamais figer le composant qui l'interroge.
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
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
/// plus que ce délai (global, pour les deux tubes) les dernières données.
const PIPE_GRACE: Duration = Duration::from_millis(300);

/// Tube de sortie lu sans thread : descripteur non bloquant, fermé (donc rendu au système) dès
/// la fin du flux ou dès qu'on abandonne. Aucune lecture ne peut rester bloquée.
struct Pipe {
    fd: Option<OwnedFd>,
    buf: Vec<u8>,
}

impl Pipe {
    fn new(fd: OwnedFd) -> io::Result<Self> {
        // SAFETY: fcntl sur un descripteur valide que nous possédons. Si le mode non bloquant
        // n'est pas acquis, une lecture pourrait bloquer indéfiniment : on refuse de continuer.
        unsafe {
            let fl = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
            if fl < 0 || libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, fl | libc::O_NONBLOCK) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(Pipe {
            fd: Some(fd),
            buf: Vec::new(),
        })
    }

    /// Lit ce qui est disponible, au plus `PUMP_MAX` octets par appel : un flux continu ne peut
    /// pas monopoliser la boucle, qui revérifie l'échéance entre deux appels. Ferme le
    /// descripteur à la fin du flux.
    fn pump(&mut self) {
        let Some(fd) = &self.fd else { return };
        let mut chunk = [0u8; 4096];
        let mut taken = 0;
        while taken < PUMP_MAX {
            // SAFETY: lecture dans un tampon local de la taille indiquée.
            let n = unsafe { libc::read(fd.as_raw_fd(), chunk.as_mut_ptr().cast(), chunk.len()) };
            if n > 0 {
                self.buf.extend_from_slice(&chunk[..n as usize]);
                taken += n as usize;
                continue;
            }
            if n < 0 {
                let e = io::Error::last_os_error();
                match e.kind() {
                    io::ErrorKind::Interrupted => continue,
                    io::ErrorKind::WouldBlock => return,
                    _ => {}
                }
            }
            self.fd = None; // fin du flux ou erreur : on ferme
            return;
        }
    }
}

/// Octets lus par tube et par tour de boucle avant de revérifier l'échéance.
const PUMP_MAX: usize = 64 * 1024;
/// Sortie capturée maximale par tube : au-delà, le flux est coupé (commande bavarde).
const OUT_MAX: usize = 16 * 1024 * 1024;

/// Attend qu'une des sorties soit lisible (au plus `ms` millisecondes).
fn wait_readable(pipes: &[&Pipe], ms: i32) {
    let mut fds: Vec<libc::pollfd> = pipes
        .iter()
        .filter_map(|p| p.fd.as_ref())
        .map(|fd| libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    if fds.is_empty() {
        thread::sleep(Duration::from_millis(ms as u64));
    } else {
        // SAFETY: tableau de pollfd valide pour la durée de l'appel.
        unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
    }
}

/// Équivalent de `Command::output` borné dans le temps (entrée standard fermée). Ni la commande,
/// ni ses descendants, ni la lecture des tubes ne peuvent dépasser `timeout` (+ 300 ms au total).
/// Un seul fil : stdout et stderr sont lus en parallèle par `poll`, sans thread à abandonner.
pub fn output(cmd: &mut Command, timeout: Duration) -> io::Result<Output> {
    output_with_input(cmd, &[], timeout)
}

/// Comme `output`, avec `input` envoyé sur l'entrée standard (puis fermée) : c'est ainsi qu'on
/// passe un secret (mot de passe) sans le mettre dans les arguments, visibles dans `ps`.
/// `input` doit tenir dans le tube (quelques Ko) : l'écriture ne bloque pas.
pub fn output_with_input(cmd: &mut Command, input: &[u8], timeout: Duration) -> io::Result<Output> {
    use std::io::Write;
    let mut child = own_group(cmd)
        .stdin(if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        // Un échec (processus déjà parti) se verra au code de sortie.
        let _ = stdin.write_all(input);
    }
    let pipes = Pipe::new(OwnedFd::from(child.stdout.take().expect("stdout"))).and_then(|o| {
        Pipe::new(OwnedFd::from(child.stderr.take().expect("stderr"))).map(|e| (o, e))
    });
    let (mut out, mut err) = match pipes {
        Ok(p) => p,
        Err(e) => {
            kill_group(&mut child);
            let _ = child.wait();
            return Err(e);
        }
    };
    let deadline = Instant::now() + timeout;
    let mut exited: Option<(ExitStatus, Instant)> = None;
    loop {
        out.pump();
        err.pump();
        if out.buf.len() > OUT_MAX || err.buf.len() > OUT_MAX {
            kill_group(&mut child);
            let _ = child.wait();
            return Err(io::Error::other(
                "sortie trop volumineuse, commande interrompue",
            ));
        }
        if exited.is_none() {
            if let Some(s) = child.try_wait()? {
                exited = Some((s, Instant::now()));
            }
        }
        let open = out.fd.is_some() || err.fd.is_some();
        match &exited {
            Some((status, _)) if !open => {
                return Ok(Output {
                    status: *status,
                    stdout: out.buf,
                    stderr: err.buf,
                });
            }
            Some((status, at)) if at.elapsed() >= PIPE_GRACE => {
                // Un descendant retient encore un tube : on garde ce qui est arrivé, les
                // descripteurs sont fermés à la sortie de la fonction.
                return Ok(Output {
                    status: *status,
                    stdout: out.buf,
                    stderr: err.buf,
                });
            }
            None if Instant::now() >= deadline => {
                kill_group(&mut child);
                let _ = child.wait();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "commande trop lente, interrompue",
                ));
            }
            _ => {}
        }
        // Sommeil court : réveil dès qu'un tube est lisible, sinon on revérifie la fin du
        // processus (qui n'est pas signalée par les tubes) toutes les 20 ms.
        wait_readable(&[&out, &err], 20);
    }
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
    fn input_goes_through_stdin() {
        let o = output_with_input(
            &mut Command::new("cat"),
            b"secret\n",
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "secret\n");
    }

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
    fn both_pipes_held_wait_one_global_grace() {
        let t = Instant::now();
        let o = output(
            Command::new("sh").args(["-c", "sleep 31339 & echo a; echo b >&2"]),
            Duration::from_secs(5),
        )
        .unwrap();
        assert!(
            t.elapsed() < Duration::from_millis(550),
            "{:?}",
            t.elapsed()
        );
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "a");
        assert_eq!(String::from_utf8_lossy(&o.stderr).trim(), "b");
        let _ = Command::new("pkill").args(["-f", "sleep 31339"]).status();
    }

    #[test]
    fn endless_output_cannot_bypass_the_timeout() {
        let t = Instant::now();
        let r = output(
            Command::new("sh").args(["-c", "yes"]),
            Duration::from_millis(300),
        );
        assert!(r.is_err());
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    }

    #[test]
    fn large_output_is_complete() {
        let o = output(
            Command::new("sh").args([
                "-c",
                "head -c 300000 /dev/zero; head -c 200000 /dev/zero >&2",
            ]),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!((o.stdout.len(), o.stderr.len()), (300_000, 200_000));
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
