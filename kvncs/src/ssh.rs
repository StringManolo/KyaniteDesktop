//! Key-only SSH server for the bore mode: all it allows is forwarding to VNC.
use std::{fs, process::{Child, Command, Stdio}};

fn keygen(path: &str) -> Result<(), String> {
    if fs::metadata(path).is_ok() { return Ok(()); }
    let ok = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "kvncs", "-f", path])
        .stdout(Stdio::null()).status().map_err(|e| format!("ssh-keygen: {e}"))?.success();
    if ok { Ok(()) } else { Err("Could not create the SSH key".into()) }
}

pub fn spawn(dir: &str, home: &str, port: u16, vnc_port: u16) -> Result<Child, String> {
    let err = |e: std::io::Error| e.to_string();
    let (host, client, auth) = (format!("{dir}/host_key"), format!("{home}/kvncs_key"), format!("{dir}/authorized_keys"));
    keygen(&host)?;
    // The client key is made once; delete authorized_keys to revoke and renew it.
    if fs::metadata(&auth).is_err() {
        let _ = fs::remove_file(&client);
        keygen(&client)?;
        fs::rename(format!("{client}.pub"), &auth).map_err(err)?;
    }
    // Package hooks may be missing: privilege separation needs this user and folder.
    let passwd = fs::read_to_string("/etc/passwd").map_err(err)?;
    if !passwd.lines().any(|l| l.starts_with("sshd:")) {
        fs::write("/etc/passwd", format!("{}\nsshd:x:74:74::/run/sshd:/usr/sbin/nologin\n", passwd.trim_end())).map_err(err)?;
    }
    fs::create_dir_all("/run/sshd").map_err(err)?;
    // sshd refuses even keys for a "!" (locked) account; "*" still allows no password.
    if let Ok(s) = fs::read_to_string("/etc/shadow") {
        if s.lines().any(|l| l.starts_with("root:!:")) { let _ = fs::write("/etc/shadow", s.replacen("root:!:", "root:*:", 1)); }
    }
    let conf = format!("{dir}/sshd_config");
    fs::write(&conf, format!("Port {port}\nListenAddress 127.0.0.1\nHostKey {host}\nAuthorizedKeysFile {auth}\nPidFile {dir}/sshd.pid\n\
        PasswordAuthentication no\nKbdInteractiveAuthentication no\nAuthenticationMethods publickey\nPermitRootLogin prohibit-password\n\
        StrictModes no\nAllowTcpForwarding local\nPermitOpen 127.0.0.1:{vnc_port}\nAllowStreamLocalForwarding no\nX11Forwarding no\n\
        AllowAgentForwarding no\nPermitTTY no\nForceCommand /bin/false\nMaxAuthTries 3\n")).map_err(err)?;
    let log = fs::File::create(format!("{dir}/ssh.log")).map_err(err)?;
    Command::new("/usr/sbin/sshd").args(["-D", "-e", "-f", &conf]).stdout(Stdio::null()).stderr(log)
        .spawn().map_err(|e| format!("sshd: {e}"))
}
