//! The packages a Python file imports, and whether its environment has them:
//! what is underlined as not installed, and what to install for it.
//!
//! The text is only skimmed and the environment's folders are only looked
//! at: no interpreter is run here. Whatever is not sure counts as there.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The modules of Python itself, of every version since 3.8 and on every
/// system.
const STANDARD: &str =
    "__future__ __main__ _thread abc aifc annotationlib antigravity argparse array ast \
    asynchat asyncio asyncore atexit audioop base64 bdb binascii binhex bisect builtins \
    bz2 cProfile calendar cgi cgitb chunk cmath cmd code codecs codeop collections \
    colorsys compileall compression concurrent configparser contextlib contextvars copy \
    copyreg crypt csv ctypes curses dataclasses datetime dbm decimal difflib dis distutils \
    doctest dummy_threading email encodings ensurepip enum errno faulthandler fcntl \
    filecmp fileinput fnmatch formatter fractions ftplib functools gc genericpath getopt \
    getpass gettext glob graphlib grp gzip hashlib heapq hmac html http idlelib imaplib \
    imghdr imp importlib inspect io ipaddress itertools json keyword lib2to3 linecache \
    locale logging lzma macpath mailbox mailcap marshal math mimetypes mmap modulefinder \
    msilib msvcrt multiprocessing netrc nis nntplib nt ntpath nturl2path numbers opcode \
    operator optparse os ossaudiodev parser pathlib pdb pickle pickletools pipes pkgutil \
    platform plistlib poplib posix posixpath pprint profile pstats pty pwd py_compile \
    pyclbr pydoc pydoc_data pyexpat queue quopri random re readline reprlib resource \
    rlcompleter runpy sched secrets select selectors shelve shlex shutil signal site smtpd \
    smtplib sndhdr socket socketserver spwd sqlite3 sre_compile sre_constants sre_parse \
    ssl stat statistics string stringprep struct subprocess sunau symbol symtable sys \
    sysconfig syslog tabnanny tarfile telnetlib tempfile termios test textwrap this \
    threading time timeit tkinter token tokenize tomllib trace traceback tracemalloc tty \
    turtle turtledemo types typing unicodedata unittest urllib uu uuid venv warnings wave \
    weakref webbrowser winreg winsound wsgiref xdrlib xml xmlrpc zipapp zipfile zipimport \
    zlib zoneinfo";

/// Modules of the programs that run Python inside them (Blender, Maya, a
/// debugger, a microcontroller, Colab): no package has them.
const HOSTED: &str = "bpy bmesh mathutils maya pymel hou nuke unreal gdb lldb idaapi idautils idc \
    ida_funcs sublime sublime_plugin vim nvim js pyodide pyscript machine micropython utime uos \
    ustruct rp2 board digitalio busio Npp editor console notepad arcpy adsk FreeCAD c4d \
    xbmc xbmcgui xbmcaddon xbmcplugin dbutils";

/// Modules whose package has another name.
const RENAMED: &[(&str, &str)] = &[
    ("Bio", "biopython"),
    ("Crypto", "pycryptodome"),
    ("Cryptodome", "pycryptodomex"),
    ("IPython", "ipython"),
    ("Levenshtein", "python-Levenshtein"),
    ("MySQLdb", "mysqlclient"),
    ("OpenSSL", "pyOpenSSL"),
    ("PIL", "pillow"),
    ("Xlib", "python-xlib"),
    ("attr", "attrs"),
    ("babel", "babel"),
    ("bs4", "beautifulsoup4"),
    ("bson", "pymongo"),
    ("charset_normalizer", "charset-normalizer"),
    ("corsheaders", "django-cors-headers"),
    ("crontab", "python-crontab"),
    ("cv2", "opencv-python"),
    ("dash_bootstrap_components", "dash-bootstrap-components"),
    ("dateutil", "python-dateutil"),
    ("decouple", "python-decouple"),
    ("discord", "discord.py"),
    ("django", "Django"),
    ("docx", "python-docx"),
    ("dotenv", "python-dotenv"),
    ("email_validator", "email-validator"),
    ("engineio", "python-engineio"),
    ("environ", "django-environ"),
    ("faiss", "faiss-cpu"),
    ("ffmpeg", "ffmpeg-python"),
    ("fitz", "PyMuPDF"),
    ("flask", "Flask"),
    ("flask_cors", "flask-cors"),
    ("flask_login", "flask-login"),
    ("flask_sqlalchemy", "flask-sqlalchemy"),
    ("geopy", "geopy"),
    ("gi", "PyGObject"),
    ("git", "GitPython"),
    ("github", "PyGithub"),
    ("gitlab", "python-gitlab"),
    ("google_auth_oauthlib", "google-auth-oauthlib"),
    ("googleapiclient", "google-api-python-client"),
    ("gradio", "gradio"),
    ("gridfs", "pymongo"),
    ("hdbscan", "hdbscan"),
    ("huggingface_hub", "huggingface-hub"),
    ("igraph", "igraph"),
    ("imblearn", "imbalanced-learn"),
    ("ipywidgets", "ipywidgets"),
    ("jinja2", "Jinja2"),
    ("jose", "python-jose"),
    ("jwt", "PyJWT"),
    ("kaleido", "kaleido"),
    ("ldap", "python-ldap"),
    ("lightning", "lightning"),
    ("magic", "python-magic"),
    ("markdown", "Markdown"),
    ("memcache", "python-memcached"),
    ("more_itertools", "more-itertools"),
    ("moviepy", "moviepy"),
    ("mpl_toolkits", "matplotlib"),
    ("multipart", "python-multipart"),
    ("mysql", "mysql-connector-python"),
    ("nacl", "PyNaCl"),
    ("nbformat", "nbformat"),
    ("netCDF4", "netCDF4"),
    ("osgeo", "GDAL"),
    ("pandas_datareader", "pandas-datareader"),
    ("pkg_resources", "setuptools"),
    ("plotly", "plotly"),
    ("pptx", "python-pptx"),
    ("prompt_toolkit", "prompt-toolkit"),
    ("psycopg2", "psycopg2-binary"),
    ("pyarrow", "pyarrow"),
    ("pyaudio", "PyAudio"),
    ("pyautogui", "PyAutoGUI"),
    ("pydantic_settings", "pydantic-settings"),
    ("pydub", "pydub"),
    ("pygments", "Pygments"),
    ("pylab", "matplotlib"),
    ("pymongo", "pymongo"),
    ("pythoncom", "pywin32"),
    ("pytorch_lightning", "pytorch-lightning"),
    ("pywintypes", "pywin32"),
    ("rdkit", "rdkit"),
    ("requests_oauthlib", "requests-oauthlib"),
    ("requests_toolbelt", "requests-toolbelt"),
    ("rest_framework", "djangorestframework"),
    ("ruamel", "ruamel.yaml"),
    ("scrapy", "Scrapy"),
    ("sentence_transformers", "sentence-transformers"),
    ("serial", "pyserial"),
    ("shapely", "shapely"),
    ("skimage", "scikit-image"),
    ("sklearn", "scikit-learn"),
    ("slack_sdk", "slack-sdk"),
    ("slugify", "python-slugify"),
    ("snowflake", "snowflake-connector-python"),
    ("socketio", "python-socketio"),
    ("socks", "PySocks"),
    ("sounddevice", "sounddevice"),
    ("soundfile", "soundfile"),
    ("speech_recognition", "SpeechRecognition"),
    ("sqlalchemy", "SQLAlchemy"),
    ("sqlite_utils", "sqlite-utils"),
    ("streamlit", "streamlit"),
    ("tables", "tables"),
    ("tabula", "tabula-py"),
    ("talib", "TA-Lib"),
    ("telegram", "python-telegram-bot"),
    ("typing_extensions", "typing-extensions"),
    ("umap", "umap-learn"),
    ("undetected_chromedriver", "undetected-chromedriver"),
    ("usb", "pyusb"),
    ("webdriver_manager", "webdriver-manager"),
    ("websocket", "websocket-client"),
    ("werkzeug", "Werkzeug"),
    ("win32api", "pywin32"),
    ("win32com", "pywin32"),
    ("win32con", "pywin32"),
    ("win32gui", "pywin32"),
    ("wx", "wxPython"),
    ("yaml", "PyYAML"),
    ("zmq", "pyzmq"),
];

/// Well-known packages called as their module.
const KNOWN: &str =
    "aiofiles aiohttp aiosqlite alembic altair anthropic anyio arch arrow arviz astropy \
    asyncpg bokeh boto3 botocore bottleneck bqplot cachetools cartopy catboost certifi \
    cffi chromadb click cloudpickle colorama contourpy coverage cryptography cupy cvxpy \
    cycler cython dash dask datasets datashader deap diffusers distributed duckdb einops \
    emcee evaluate faker fastapi fastparquet filelock folium fsspec gensim geopandas \
    graphviz greenlet gymnasium h5py holoviews httpx humanize hvplot hypothesis idna \
    imageio ipykernel ipympl itables jax joblib jsonschema jupyter keras kiwisolver \
    langchain librosa lightgbm llvmlite loguru lxml mapclassify matplotlib mlflow mlxtend \
    mne mplfinance mpmath msgpack mypy networkx nibabel nltk notebook numba numexpr numpy \
    openai openpyxl optuna orjson osmnx packaging pandas panel paramiko patsy pendulum \
    pingouin pint pip platformdirs playwright plotnine polars pooch prophet psutil psycopg \
    py pydantic pydeck pydot pygame pygraphviz pymc pymysql pynput pyodbc pyparsing pypdf \
    pyperclip pyproj pyspark pyte pytesseract pytest pytz pyvista qrcode quandl rasterio \
    ray redis regex reportlab requests rich safetensors scipy seaborn selenium setuptools \
    simpy six sktime snowballstemmer sortedcontainers spacy sqlglot sqlmodel statsmodels \
    stripe sympy tabulate tenacity tensorboard tensorflow termcolor textblob tiktoken timm \
    tokenizers toml torch torchaudio torchvision tornado tqdm traitlets transformers \
    trimesh trio twilio typer tzdata tzlocal ujson urllib3 uvicorn uvloop vaex vtk wandb \
    watchdog websockets wheel wikipedia wordcloud xarray xgboost xlrd xlsxwriter xlwings \
    yellowbrick yfinance zarr";

/// A module a file imports.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Import {
    /// As written: `sklearn.linear_model`.
    pub path: String,
    /// The bytes of its first name.
    pub start: usize,
    pub end: usize,
}

impl Import {
    /// `sklearn`.
    pub fn module(&self) -> &str {
        self.path.split('.').next().unwrap_or_default()
    }
}

/// The package to install for a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// Empty when it has to be asked for.
    pub name: String,
    /// It is known to be the one. Otherwise it is only called as the module.
    pub known: bool,
}

/// The package of the module `path`, a dotted one.
pub fn package_of(path: &str) -> Package {
    let known = |name: &str| Package {
        name: name.to_string(),
        known: true,
    };
    let mut parts = path.split('.');
    let module = parts.next().unwrap_or_default();
    if let Some((_, p)) = RENAMED.iter().find(|(m, _)| *m == module) {
        return known(p);
    }
    if KNOWN.split(' ').any(|k| k == module) {
        return known(module);
    }
    // folders that many packages share
    let name = match module {
        "google" => match (parts.next(), parts.next()) {
            (Some("protobuf"), _) => return known("protobuf"),
            (Some("genai"), _) => return known("google-genai"),
            (Some("cloud"), Some(p)) => format!("google-cloud-{}", p.replace('_', "-")),
            _ => String::new(),
        },
        "azure" => match (parts.next(), parts.next()) {
            (Some(a), Some(b)) => format!("azure-{a}-{b}"),
            (Some(a), None) => format!("azure-{a}"),
            _ => String::new(),
        },
        _ => module.to_string(),
    };
    Package { name, known: false }
}

/// Whether `module` comes with Python, or with the place code runs in.
pub fn is_standard(module: &str) -> bool {
    let mut without = STANDARD.split(' ').chain(HOSTED.split(' '));
    module.starts_with('_') || without.any(|m| m == module)
}

/// Whether `text` is a package as pip and uv take it: `numpy`,
/// `uvicorn[standard]`, `pandas>=2,<3`. No option, address or file.
pub fn is_requirement(text: &str) -> bool {
    let name = |s: &str| {
        let b = s.as_bytes();
        let ends = [b.first(), b.last()];
        ends.iter()
            .all(|c| c.is_some_and(|c| c.is_ascii_alphanumeric()))
            && b.iter()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(c))
    };
    let at = text.find(['<', '>', '=', '!', '~']).unwrap_or(text.len());
    let (head, versions) = text.split_at(at);
    let head_ok = match head.split_once('[') {
        Some((n, extras)) => {
            name(n)
                && extras
                    .strip_suffix(']')
                    .is_some_and(|e| e.split(',').all(name))
        }
        None => name(head),
    };
    let version = |v: &str| {
        let rest = ["===", "==", ">=", "<=", "!=", "~=", "<", ">"]
            .iter()
            .find_map(|op| v.strip_prefix(op));
        rest.is_some_and(|r| {
            !r.is_empty()
                && r.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".*+!-_".contains(&c))
        })
    };
    head_ok && (versions.is_empty() || versions.split(',').all(version))
}

// ----- what a file imports ---------------------------------------------------

/// The modules `text` imports, but not its own (`from . import x`) and not
/// those it can do without (`try: import x`).
pub fn imports(text: &str) -> Vec<Import> {
    let mut found = Vec::new();
    // the blocks the line is in: how far their first line is indented, and
    // whether an import that fails is caught there
    let mut blocks: Vec<(usize, bool)> = Vec::new();
    let mut state = State::default();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let whole = state.is_start();
        let code = state.skim(line);
        if !whole {
            continue;
        }
        let body = line.trim_start_matches([' ', '\t']);
        let indent = line.len() - body.len();
        let body = body.trim_end();
        if body.is_empty() || body.starts_with('#') {
            continue;
        }
        blocks.retain(|(i, _)| *i < indent);
        let code = code.trim_end();
        let caught = blocks.iter().any(|b| b.1);
        if code.ends_with(':') {
            let word = body.split(|c: char| !c.is_alphanumeric()).next();
            blocks.push((indent, matches!(word, Some("try" | "except"))));
        } else if !caught && (body.starts_with("import") || body.starts_with("from")) {
            statement(&line[..code.len()], start, indent, &mut found);
        }
    }
    found
}

/// Reads one `import a.b as c, d` or `from a.b import c`.
fn statement(line: &str, start: usize, indent: usize, found: &mut Vec<Import>) {
    let is_path = |p: &str| {
        !p.is_empty()
            && p.split('.').all(|n| {
                n.starts_with(|c: char| c.is_alphabetic() || c == '_')
                    && n.chars().all(|c| c.is_alphanumeric() || c == '_')
            })
    };
    let mut add = |at: usize, path: &str| {
        let first = path.split('.').next().unwrap_or_default().len();
        found.push(Import {
            path: path.to_string(),
            start: start + at,
            end: start + at + first,
        });
    };
    let body = &line[indent..];
    let word = |keyword: &str| {
        let rest = body.strip_prefix(keyword)?;
        rest.starts_with([' ', '\t'])
            .then_some(indent + keyword.len())
    };
    // where the word after `at` starts, and the word
    let next = |at: usize, end: usize| {
        let part = &line[at..end];
        let own = part.trim_start();
        let from = at + part.len() - own.len();
        (from, own.split_whitespace().next().unwrap_or_default())
    };
    if let Some(at) = word("from") {
        let (from, path) = next(at, line.len());
        let (_, then) = next(from + path.len(), line.len());
        if is_path(path) && then == "import" {
            // the folders that packages share need what is taken from them
            let shared = ["google", "azure", "google.cloud"].contains(&path);
            let (_, name) = next(
                line.find(" import ").map_or(line.len(), |i| i + 8),
                line.len(),
            );
            let name = name.trim_matches([',', '(', ')']);
            if shared && is_path(name) {
                add(from, &format!("{path}.{name}"));
            } else {
                add(from, path);
            }
        }
    } else if let Some(mut at) = word("import") {
        let end = line.find(';').unwrap_or(line.len());
        while at < end {
            let stop = line[at..end].find(',').map_or(end, |i| at + i);
            let (from, path) = next(at, stop);
            if !is_path(path) {
                return;
            }
            add(from, path);
            at = stop + 1;
        }
    }
}

/// Where a skimmed text is: in a string, in brackets, or on a line that
/// goes on.
#[derive(Default)]
struct State {
    /// The quote of the string of several lines it is in.
    quote: Option<u8>,
    depth: usize,
    goes_on: bool,
}

impl State {
    fn is_start(&self) -> bool {
        self.quote.is_none() && self.depth == 0 && !self.goes_on
    }

    /// Goes over `line` and gives it without the comment at its end.
    fn skim<'a>(&mut self, line: &'a str) -> &'a str {
        let b = line.as_bytes();
        let mut i = 0;
        self.goes_on = false;
        while i < b.len() {
            if let Some(q) = self.quote {
                if b[i] == b'\\' {
                    i += 2;
                } else if b[i..].starts_with(&[q, q, q]) {
                    self.quote = None;
                    i += 3;
                } else {
                    i += 1;
                }
                continue;
            }
            match b[i] {
                b'#' => return &line[..i],
                q @ (b'"' | b'\'') if b[i..].starts_with(&[q, q, q]) => {
                    self.quote = Some(q);
                    i += 3;
                    continue;
                }
                q @ (b'"' | b'\'') => {
                    // to its end, on this line
                    i += 1;
                    while i < b.len() && b[i] != q {
                        i += if b[i] == b'\\' { 2 } else { 1 };
                    }
                }
                b'(' | b'[' | b'{' => self.depth += 1,
                b')' | b']' | b'}' => self.depth = self.depth.saturating_sub(1),
                b'\\' => self.goes_on = line[i + 1..].trim().is_empty(),
                _ => {}
            }
            i += 1;
        }
        line
    }
}

// ----- what an environment has -----------------------------------------------

/// The folders the packages of the environment at `prefix` are in. None when
/// its files do not tell: it also uses the packages of another Python.
pub fn package_folders(prefix: &Path) -> Option<Vec<PathBuf>> {
    let cfg = std::fs::read_to_string(prefix.join("pyvenv.cfg")).unwrap_or_default();
    let shares = |l: &str| {
        let (k, v) = l.split_once('=').unwrap_or_default();
        k.trim()
            .eq_ignore_ascii_case("include-system-site-packages")
            && v.trim().eq_ignore_ascii_case("true")
    };
    if cfg.lines().any(shares) {
        return None;
    }
    let mut found = Vec::new();
    for lib in ["lib", "lib64"] {
        let versions = std::fs::read_dir(prefix.join(lib)).into_iter().flatten();
        for v in versions.flatten() {
            let python = v.file_name().to_string_lossy().starts_with("python");
            let site = v.path().join("site-packages");
            if python && site.is_dir() {
                found.push(site);
            }
        }
    }
    let windows = prefix.join("Lib").join("site-packages");
    if found.is_empty() && windows.is_dir() {
        found.push(windows);
    }
    (!found.is_empty()).then_some(found)
}

/// The module a file or folder is, by its name.
fn module_name(name: &str, is_dir: bool) -> Option<&str> {
    let module = if is_dir {
        name
    } else {
        // six.py, _cffi_backend.cpython-312-x86_64-linux-gnu.so, x.pyd
        let ext = name.rsplit_once('.')?.1;
        if !["py", "pyi", "pyc", "pyx", "so", "pyd", "dylib"].contains(&ext) {
            return None;
        }
        name.split('.').next()?
    };
    let ok = module.chars().all(|c| c.is_alphanumeric() || c == '_');
    (ok && !module.is_empty()).then_some(module)
}

/// The modules in folder `dir`.
pub fn modules_in(dir: &Path, into: &mut HashSet<String>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        // (a link to a folder is one)
        let is_dir = !name.contains('.') && e.path().is_dir();
        if let Some(m) = module_name(&name, is_dir) {
            into.insert(m.to_string());
        }
    }
}

/// The modules of the package folders `sites`, with those that are only
/// linked there (`pip install -e`).
pub fn installed(sites: &[PathBuf]) -> HashSet<String> {
    /// The files that link the others are short.
    const SHORT: u64 = 1 << 20;
    let read = |p: &Path| {
        let short = std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() < SHORT);
        short.then(|| std::fs::read(p).ok()).flatten()
    };
    let mut found = HashSet::new();
    for site in sites {
        modules_in(site, &mut found);
        for e in std::fs::read_dir(site).into_iter().flatten().flatten() {
            let path = e.path();
            if path.extension().is_none_or(|x| x != "pth") {
                continue;
            }
            let text = read(&path).unwrap_or_default();
            for line in String::from_utf8_lossy(&text).lines().map(str::trim) {
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let Some(rest) = line.strip_prefix("import ") else {
                    modules_in(&site.join(line), &mut found);
                    continue;
                };
                // a finder: the modules it knows are among its strings
                let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_');
                let finder = &rest[..end.unwrap_or(rest.len())];
                let Some(code) = read(&site.join(format!("{finder}.py"))) else {
                    continue;
                };
                let code = String::from_utf8_lossy(&code);
                let strings = code.split(['\'', '"']);
                found.extend(strings.filter_map(|s| {
                    let s = s.split('.').next()?;
                    module_name(s, true).map(String::from)
                }));
            }
        }
    }
    found
}

/// The most entries looked at for a project's own modules.
const MOST: usize = 5000;

/// Those of `wanted` that are modules somewhere in the project at `root`: it
/// may put any of its folders on Python's path.
pub fn in_project(root: &Path, wanted: &HashSet<String>) -> HashSet<String> {
    const DEPTH: usize = 4;
    let mut found = HashSet::new();
    let mut left = MOST;
    let mut level = vec![root.to_path_buf()];
    for _ in 0..DEPTH {
        let mut below = Vec::new();
        for dir in level {
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if left == 0 {
                    return found;
                }
                left -= 1;
                let name = e.file_name();
                let name = name.to_string_lossy();
                let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
                if let Some(m) = module_name(&name, is_dir).filter(|m| wanted.contains(*m)) {
                    found.insert(m.to_string());
                }
                let skip = name.starts_with('.') || name == "node_modules" || name == "__pycache__";
                if is_dir && !skip && !e.path().join("pyvenv.cfg").is_file() {
                    below.push(e.path());
                }
            }
        }
        level = below;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(text: &str) -> Vec<String> {
        let all = imports(text);
        for i in &all {
            assert_eq!(&text[i.start..i.end], i.module());
        }
        all.into_iter().map(|i| i.path).collect()
    }

    #[test]
    fn what_a_file_imports() {
        let text = "import numpy as np, pandas  # import no\n\
            from sklearn.linear_model import (\n    Ridge,\n    import_me)\n\
            \"\"\"\nimport quoted\n\"\"\"\n\
            # import comment\n\
            x = 'import string'; y = \"it's\"\n\
            def f():\n\timport cv2\n\
            from . import own\nfrom .own import x\n\
            importlib.reload(x)\nimport os; print(1)\n\
            from \u{e9}t\u{e9} import x\r\nimport last";
        assert_eq!(
            paths(text),
            [
                "numpy",
                "pandas",
                "sklearn.linear_model",
                "cv2",
                "os",
                "\u{e9}t\u{e9}",
                "last"
            ]
        );
        assert_eq!(paths("x = \\\nimport no\nimport yes\n"), ["yes"]);
        assert_eq!(paths("import \nimport 1\nfrom x\nimport a.\n"), [""; 0]);
        let shared = "from google.cloud import storage\nfrom google import genai\n";
        assert_eq!(paths(shared), ["google.cloud.storage", "google.genai"]);
        // %pip and !pip are IPython's
        assert_eq!(paths("%pip install x\n!ls (\n"), [""; 0]);
    }

    #[test]
    fn what_a_file_can_do_without() {
        let text = "try:\n    import fast\nexcept ImportError:\n    import slow\n\
            try:  # why\n    if x:\n        import deep\nfinally:\n    pass\n\
            if TYPE_CHECKING:\n    import typed\nimport after\n";
        assert_eq!(paths(text), ["typed", "after"]);
    }

    #[test]
    fn packages() {
        let of = |m: &str| {
            let p = package_of(m);
            (p.name, p.known)
        };
        let is = |n: &str, known| (n.to_string(), known);
        assert_eq!(of("cv2"), is("opencv-python", true));
        assert_eq!(of("sklearn.linear_model"), is("scikit-learn", true));
        assert_eq!(of("numpy"), is("numpy", true));
        assert_eq!(of("my_thing"), is("my_thing", false));
        assert_eq!(of("google"), is("", false));
        assert_eq!(
            of("google.cloud.storage"),
            is("google-cloud-storage", false)
        );
        assert!(is_standard("os") && is_standard("distutils") && !is_standard("numpy"));
        for (m, p) in RENAMED {
            assert!(!is_standard(m) && is_requirement(p), "{m} {p}");
        }
    }

    #[test]
    fn requirements() {
        for ok in [
            "numpy",
            "a",
            "uvicorn[standard]",
            "pandas>=2,<3",
            "ruamel.yaml==0.18.*",
        ] {
            assert!(is_requirement(ok), "{ok}");
        }
        for no in [
            "",
            "-r",
            "--index-url=x",
            "a b",
            "x;y",
            "x@http://y",
            "./x",
            "..",
            "a>",
            "a[",
            "a[]",
            "a==1;b",
            "$(x)",
            "a'b",
            "a==1 --pre",
        ] {
            assert!(!is_requirement(no), "{no}");
        }
    }

    #[test]
    fn what_an_environment_has() {
        let dir = std::env::temp_dir().join(format!("nex-packages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let site = dir.join("env/lib/python3.12/site-packages");
        let own = dir.join("project/src/own");
        for d in [&site.join("numpy"), &site.join("numpy-2.0.dist-info"), &own] {
            std::fs::create_dir_all(d).unwrap();
        }
        let write = |name: &str, text: &str| std::fs::write(site.join(name), text).unwrap();
        write("six.py", "");
        write("fast.cpython-312-x86_64-linux-gnu.so", "");
        write("README.txt", "");
        write("a.pth", &format!("{}\n", own.parent().unwrap().display()));
        write(
            "b.pth",
            "import __editable___x_finder; __editable___x_finder.install()\n",
        );
        write(
            "__editable___x_finder.py",
            "MAPPING = {'linked': '/x/linked'}\n",
        );
        let cfg = dir.join("env/pyvenv.cfg");
        std::fs::write(
            &cfg,
            "home = /usr/bin\ninclude-system-site-packages = false\n",
        )
        .unwrap();
        let sites = package_folders(&dir.join("env")).unwrap();
        let has = installed(&sites);
        for m in ["numpy", "six", "fast", "own", "linked"] {
            assert!(has.contains(m), "{m}");
        }
        assert!(!has.contains("README") && !has.contains("pandas"));
        std::fs::write(&cfg, "include-system-site-packages = true\n").unwrap();
        assert_eq!(package_folders(&dir.join("env")), None);

        let wanted = ["own", "pandas"].map(String::from).into();
        let found = in_project(&dir.join("project"), &wanted);
        assert_eq!(found, HashSet::from(["own".to_string()]));
        std::fs::remove_dir_all(&dir).ok();
    }
}
