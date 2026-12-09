//! The shared input: a deterministic, E:-shaped volume. Folders with Pareto-distributed sizes in a random tree, four
//! naming styles, and an MFT order made of runs of each folder's files, shuffled together: small folders are mostly one
//! run, big folders and a fifth of the small ones are scattered across the reference range (like Wallhaven and
//! Yandex-Reverse on E:). Records are produced in MFT order (file reference ascending), as an MFT sweep gives them.

pub const VOLUME: i64 = 1;

pub struct Folder {
    pub parent: u32, // folder id of the parent; 0 for the root
    pub name: String,
    pub path: String,
    pub files: u64,
    pub style: u8,
}

pub struct Run {
    pub folder: u32, // folder id
    pub first: u64,  // the first name index within the folder
    pub len: u64,
}

pub struct Dataset {
    pub n: u64,
    pub folders: Vec<Folder>, // index j is folder id j + 1; folder id 1 is the root
    pub runs: Vec<Run>,
    pub run_start: Vec<u64>,
}

pub struct Rec {
    pub i: u64,
    pub file_id: i64,
    pub file_ref: i64,
    pub folder: u32,
    pub name: Vec<u8>,
    pub ext: i64,
    pub kind: i64,
    pub size: i64,
    pub mtime: i64,
    pub created: i64,
}

pub fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(1);
        mix(self.0)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

const WORDS: [&str; 8] = ["Photos", "Tumblr", "Wallhaven", "Set", "Album", "Incoming", "Pinterest", "Gallery"];

impl Dataset {
    pub fn new(n: u64) -> Dataset {
        let mut rng = Rng(42);
        let count = (n / 170).max(1_000) as usize;
        let mut folders: Vec<Folder> = Vec::with_capacity(count);
        folders.push(Folder { parent: 0, name: String::new(), path: String::new(), files: 0, style: 0 });
        for j in 1..count {
            let id = j as u32 + 1;
            // The first 300 hang from the root; the rest from a random earlier folder, so the tree gets deep in places.
            let parent = if j <= 300 { 1 } else { 2 + rng.below(j as u64 - 1) as u32 };
            let word = WORDS[rng.below(WORDS.len() as u64) as usize];
            let name = format!("{word} {id}");
            let path = {
                let p = &folders[parent as usize - 1].path;
                if p.is_empty() { name.clone() } else { format!("{p}\\{name}") }
            };
            folders.push(Folder { parent, name, path, files: 0, style: (mix(id as u64) % 4) as u8 });
        }
        // Pareto sizes (alpha 1.15, minimum 10, capped at 1.2M), scaled to n.
        let raw: Vec<f64> = (1..count).map(|_| (10.0 * rng.unit().max(1e-12).powf(-1.0 / 1.15)).min(1_200_000.0)).collect();
        let sum: f64 = raw.iter().sum();
        let mut total = 0u64;
        for (j, r) in raw.iter().enumerate() {
            let files = ((r * n as f64 / sum).round() as u64).max(1);
            folders[j + 1].files = files;
            total += files;
        }
        // Fix the total on the largest folder.
        let largest = (1..count).max_by_key(|&j| folders[j].files).unwrap();
        if total > n {
            folders[largest].files -= total - n;
        } else {
            folders[largest].files += n - total;
        }
        let mut runs = Vec::new();
        for (j, f) in folders.iter().enumerate().skip(1) {
            let id = j as u32 + 1;
            let scattered = f.files > 5_000 || mix(id as u64 ^ 0x5ca7) % 5 == 0;
            if !scattered {
                runs.push(Run { folder: id, first: 0, len: f.files });
                continue;
            }
            let mut at = 0;
            while at < f.files {
                let len = (1 + rng.below(3_000)).min(f.files - at);
                runs.push(Run { folder: id, first: at, len });
                at += len;
            }
        }
        for k in (1..runs.len()).rev() {
            let o = rng.below(k as u64 + 1) as usize;
            runs.swap(k, o);
        }
        let mut run_start = Vec::with_capacity(runs.len());
        let mut at = 0;
        for r in &runs {
            run_start.push(at);
            at += r.len;
        }
        assert_eq!(at, n);
        Dataset { n, folders, runs, run_start }
    }

    pub fn folder_count(&self) -> u32 {
        self.folders.len() as u32
    }

    /// The name and extension code of name index `k` of folder `id`.
    pub fn name(&self, id: u32, k: u64) -> (Vec<u8>, i64) {
        let h = mix(((id as u64) << 32) ^ k);
        let s = match self.folders[id as usize - 1].style {
            0 => format!("IMG_{k:06}.jpg"),
            1 => format!("wallhaven-{:06x}{k:x}.jpg", h & 0xff_ffff),
            2 => format!("tumblr_{h:016x}_{k:x}.png"),
            _ => {
                let ext = if h % 10 == 0 { "mp4" } else { "jpg" };
                format!("Some Album Title - Part {k} [{:08x}].{ext}", h as u32)
            }
        };
        let ext = if s.ends_with(".png") { 2 } else if s.ends_with(".mp4") { 3 } else { 1 };
        (s.into_bytes(), ext)
    }

    /// The records of MFT-order indexes `a..b`, in that order.
    pub fn records(&self, a: u64, b: u64) -> Vec<Rec> {
        let mut out = Vec::with_capacity((b - a) as usize);
        if a >= b {
            return out;
        }
        let mut r = self.run_start.partition_point(|&s| s <= a) - 1;
        let mut i = a;
        while i < b {
            let run = &self.runs[r];
            let end = (self.run_start[r] + run.len).min(b);
            while i < end {
                let k = run.first + (i - self.run_start[r]);
                out.push(self.record(i, run.folder, k));
                i += 1;
            }
            r += 1;
        }
        out
    }

    pub fn record(&self, i: u64, folder: u32, k: u64) -> Rec {
        let (name, ext) = self.name(folder, k);
        let h = mix(i ^ 0xf11e);
        let mtime = 130_000_000_000_000_000 + (h % 50_000_000_000_000_000) as i64;
        Rec {
            i,
            file_id: i as i64 + 1,
            file_ref: file_ref(i),
            folder,
            name,
            kind: if ext == 3 { 1 } else { 0 },
            ext,
            size: 50_000 + (h >> 7) as i64 % 9_950_000,
            mtime,
            created: mtime - (h >> 13) as i64 % 1_000_000_000,
        }
    }

    /// The location key of a folder's path: the volume's serial, then its lower-cased path (an approximation of the
    /// rules' key, with the same length).
    pub fn path_key(&self, id: u32) -> Vec<u8> {
        let mut k = 0x0e0e_0e0eu64.to_be_bytes().to_vec();
        k.extend(self.folders[id as usize - 1].path.to_ascii_lowercase().bytes());
        k
    }

    /// Folder ids split into `k` contiguous ranges of about equal file counts: the shard or bucket of each folder.
    pub fn folder_ranges(&self, k: usize) -> Vec<u32> {
        let per = self.n.div_ceil(k as u64).max(1);
        let mut of = vec![0u32; self.folders.len() + 1];
        let mut acc = 0u64;
        for (j, f) in self.folders.iter().enumerate() {
            of[j + 1] = ((acc / per) as usize).min(k - 1) as u32;
            acc += f.files;
        }
        of
    }
}

/// The file reference of MFT-order index `i`: ascending, with gaps where directories and other records sit.
pub fn file_ref(i: u64) -> i64 {
    (1i64 << 48) | (i as i64 * 101 / 100 + 64)
}

/// The rules' name key, approximated: the name lower-cased (ASCII), as `path_name_key` gives it.
pub fn name_key(name: &[u8]) -> Vec<u8> {
    name.to_ascii_lowercase()
}
