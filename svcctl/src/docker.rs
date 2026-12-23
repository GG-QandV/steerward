use std::process::Command;

#[derive(Debug, Clone)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub state: String,
    pub status: String,
    pub project: String,
    pub service: String,
}

/// One `docker ps -a` call. Err — docker is unavailable.
pub fn list() -> Result<Vec<Container>, String> {
    let format = "{{.ID}}\t{{.Names}}\t{{.State}}\t{{.Status}}\t{{.Label \"com.docker.compose.project\"}}\t{{.Label \"com.docker.compose.service\"}}";
    let out = Command::new("timeout")
        .args(["5", "docker", "ps", "-a", "--no-trunc", "--format", format])
        .output()
        .map_err(|e| format!("docker: {e}"))?;
    if !out.status.success() {
        return Err(format!("docker ps: code {:?}", out.status.code()));
    }
    Ok(parse(&String::from_utf8_lossy(&out.stdout)))
}

pub fn parse(text: &str) -> Vec<Container> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() == 6).then(|| Container {
                id: f[0].into(),
                name: f[1].into(),
                state: f[2].into(),
                status: f[3].into(),
                project: f[4].into(),
                service: f[5].into(),
            })
        })
        .collect()
}
