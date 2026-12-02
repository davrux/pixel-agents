//! Client-bundle resources stay local (HTTP-38).
//!
//! The Electron renderer is served from `app://bundle`, so `/fonts/`, `/sounds/`, `/charparts/`,
//! `/deepfilter/`, `/mediapipe/`, `/jsdos/` and `/emulatorjs/` resolve to the packaged copy and
//! never to the server (the gated ones would 401 without a bearer). The native client does the same
//! by not having a URL for any of them: each is a directory next to the binary, found once at
//! start-up, and the only crates that read them take a path.
//!
//! Where the directory is, in the order tried:
//!
//! 1. `PIXEL_NATIVE_RESOURCES` (tests, a portable unpacked build);
//! 2. `<exe dir>/resources` (the Linux AppImage's `usr/bin`, a plain release folder, Windows);
//! 3. `<exe dir>/../share/pixel-agents-native/resources` (an installed prefix);
//! 4. `<exe dir>/../Resources` (a macOS `.app`);
//! 5. a development checkout's `client/public` (only where `debug_assertions` is on, so a release
//!    build can never quietly depend on the source tree).

use std::path::{Path, PathBuf};

/// One class of bundled resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resource {
    /// `FSPixelSansUnicode-Regular.ttf`.
    Fonts,
    /// Sound files (referenced by no code today, shipped for parity: HTTP-38).
    Sounds,
    /// The character generator's part sheets.
    CharParts,
    /// The DeepFilterNet3 model archive.
    DeepFilter,
    /// The selfie segmenter model.
    MediaPipe,
    /// js-dos (served to the arcade page by the helper's own protocol).
    JsDos,
    /// EmulatorJS data (console emulators). The repository does not carry it today (the server
    /// would answer `/emulatorjs/data/...` gated), so a bundle without it is complete; one that
    /// has it is located and served to the arcade page like js-dos.
    EmulatorJs,
}

impl Resource {
    /// Every class.
    pub const ALL: [Resource; 7] = [
        Resource::Fonts,
        Resource::Sounds,
        Resource::CharParts,
        Resource::DeepFilter,
        Resource::MediaPipe,
        Resource::JsDos,
        Resource::EmulatorJs,
    ];

    /// The directory name, the same as under the client's `public/`.
    pub fn dir_name(self) -> &'static str {
        match self {
            Resource::Fonts => "fonts",
            Resource::Sounds => "sounds",
            Resource::CharParts => "charparts",
            Resource::DeepFilter => "deepfilter",
            Resource::MediaPipe => "mediapipe",
            Resource::JsDos => "jsdos",
            Resource::EmulatorJs => "emulatorjs",
        }
    }

    /// Whether a bundle without this class is incomplete (and worth a warning at start-up).
    pub fn required(self) -> bool {
        self != Resource::EmulatorJs
    }
}

/// The server paths that must never be requested (the left column of http.md 3.21).
pub const SERVER_NEVER: [&str; 7] = [
    "/fonts/",
    "/sounds/",
    "/charparts/",
    "/deepfilter/",
    "/mediapipe/",
    "/jsdos/",
    "/emulatorjs/",
];

/// Whether a request path names a client-bundle resource. The network layer refuses these rather
/// than sending them: a 401 from a gated route is not an answer a feature should ever wait for.
pub fn is_bundle_path(path: &str) -> bool {
    SERVER_NEVER.iter().any(|p| path.starts_with(p))
}

/// The directory holding the bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resources {
    root: PathBuf,
}

impl Resources {
    /// A bundle rooted at `root` (tests).
    pub fn at(root: &Path) -> Resources {
        Resources {
            root: root.to_path_buf(),
        }
    }

    /// The first existing candidate (see the module docs), or `None`.
    pub fn locate() -> Option<Resources> {
        let exe = std::env::current_exe().ok();
        let dir = exe.as_deref().and_then(Path::parent);
        let env = std::env::var_os("PIXEL_NATIVE_RESOURCES").map(PathBuf::from);
        Self::locate_in(env, dir)
    }

    /// [`locate`](Self::locate) over an explicit environment value and executable directory.
    pub fn locate_in(env: Option<PathBuf>, exe_dir: Option<&Path>) -> Option<Resources> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        candidates.extend(env);
        if let Some(d) = exe_dir {
            candidates.push(d.join("resources"));
            candidates.push(d.join("../share/pixel-agents-native/resources"));
            candidates.push(d.join("../Resources"));
        }
        if cfg!(debug_assertions) {
            candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../client/public"));
        }
        candidates
            .into_iter()
            .find(|c| c.join(Resource::Fonts.dir_name()).is_dir())
            .map(|root| Resources { root })
    }

    /// The root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The directory of one class.
    pub fn dir(&self, r: Resource) -> PathBuf {
        self.root.join(r.dir_name())
    }

    /// The bundled pixel font.
    pub fn pixel_font(&self) -> PathBuf {
        self.dir(Resource::Fonts)
            .join("FSPixelSansUnicode-Regular.ttf")
    }

    /// The DeepFilterNet3 model archive (`DeepFilterNet3_onnx.tar.gz`), for `pa-audio`.
    pub fn deepfilter_model(&self) -> PathBuf {
        self.dir(Resource::DeepFilter)
            .join("DeepFilterNet3_onnx.tar.gz")
    }

    /// The selfie segmenter, for `pa-conference` (`CallOptions::segmenter_model`).
    pub fn segmenter_model(&self) -> PathBuf {
        self.dir(Resource::MediaPipe)
            .join("selfie_segmenter.tflite")
    }

    /// Which REQUIRED classes are missing from this bundle, for the log line at start-up.
    pub fn missing(&self) -> Vec<Resource> {
        Resource::ALL
            .into_iter()
            .filter(|r| r.required() && !self.dir(*r).is_dir())
            .collect()
    }

    /// Every class absent from this bundle, optional ones included.
    pub fn absent(&self) -> Vec<Resource> {
        Resource::ALL
            .into_iter()
            .filter(|r| !self.dir(*r).is_dir())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_38_bundle_paths_are_recognised_and_server_paths_are_not() {
        for p in [
            "/fonts/x.ttf",
            "/deepfilter/df.js",
            "/mediapipe/selfie_segmenter.tflite",
            "/jsdos/js-dos.js",
            "/emulatorjs/data/x",
        ] {
            assert!(is_bundle_path(p), "{p}");
        }
        for p in [
            "/art/char/char_0",
            "/assets/tiled/sets.json",
            "/arcade/content/x",
            "/tv/uponu/1,2/abc",
            "/health",
        ] {
            assert!(!is_bundle_path(p), "{p}");
        }
    }

    #[test]
    fn http_38_the_bundle_is_found_by_directory_not_by_url() {
        let d = std::env::temp_dir().join(format!("pa-app-res-{}", std::process::id()));
        std::fs::create_dir_all(d.join("resources/fonts")).unwrap();
        let r = Resources::locate_in(None, Some(&d)).unwrap();
        assert_eq!(r.root(), d.join("resources"));
        assert!(r.missing().contains(&Resource::DeepFilter));
        // All seven classes of HTTP-38 are located; the optional one is reported absent but is not
        // a defect of the bundle.
        assert_eq!(Resource::ALL.len(), 7);
        assert!(r.absent().contains(&Resource::EmulatorJs));
        assert!(!r.missing().contains(&Resource::EmulatorJs));
        std::fs::create_dir_all(d.join("resources/emulatorjs")).unwrap();
        assert!(!r.absent().contains(&Resource::EmulatorJs));
        assert_eq!(r.dir(Resource::EmulatorJs), d.join("resources/emulatorjs"));
        assert_eq!(
            r.pixel_font(),
            d.join("resources/fonts/FSPixelSansUnicode-Regular.ttf")
        );
        // The environment wins.
        std::fs::create_dir_all(d.join("env/fonts")).unwrap();
        let r = Resources::locate_in(Some(d.join("env")), Some(&d)).unwrap();
        assert_eq!(r.root(), d.join("env"));
        assert_eq!(
            Resources::locate_in(None, Some(&d.join("nowhere"))).is_some(),
            cfg!(debug_assertions)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// No crate of the workspace builds a server URL for a bundled resource. A grep, like the
    /// repository's other contract checks: the contract is "no path to ask for", and a literal
    /// is where a path would come from. `pa-webhost` is not a member and serves these from its own
    /// bundle; `pa-app` names them here only to refuse them.
    #[test]
    fn http_38_no_crate_asks_the_server_for_a_bundled_resource() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut offenders = Vec::new();
        for entry in std::fs::read_dir(&crates).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "pa-app" || name == "pa-webhost" {
                continue;
            }
            scan(&entry.path().join("src"), &mut offenders);
        }
        assert!(
            offenders.is_empty(),
            "server requests for bundled resources: {offenders:#?}"
        );
    }

    fn scan(dir: &Path, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                scan(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let Ok(text) = std::fs::read_to_string(&p) else {
                    continue;
                };
                for (i, line) in text.lines().enumerate() {
                    let t = line.trim_start();
                    if t.starts_with("//") {
                        continue;
                    }
                    for pat in SERVER_NEVER {
                        let quoted = format!("\"{pat}");
                        let fmt = format!("{{origin}}{pat}");
                        if line.contains(&quoted)
                            && (line.contains("http")
                                || line.contains("get(")
                                || line.contains("fetch")
                                || line.contains(&fmt))
                        {
                            out.push(format!("{}:{}: {}", p.display(), i + 1, line.trim()));
                        }
                    }
                }
            }
        }
    }
}
