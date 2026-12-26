//! Cleanup recommendations: what is safe to delete, and what to look at first.
//!
//! "Safe" means the owning tool rebuilds or re-downloads it on demand (caches,
//! build output). "Review" means it is real data the user may still want
//! (models, emulators, old projects' dependencies, installers).
//!
//! Rules run in table order and each folder is claimed by at most one rule,
//! so specific rules must come before broad ones (e.g. Homebrew before the
//! catch-all "app caches").

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::exclude::List;
use crate::sysinfo::SysInfo;
use crate::tree::Tree;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Safe,
    Review,
}

// Each platform's table uses only some finders.
#[allow(dead_code)]
enum Find {
    /// Home-relative paths; each existing one is an item. A `*` segment
    /// matches any folder name.
    Paths(&'static [&'static str]),
    /// Every child of a folder, except names starting with these prefixes.
    ChildrenOf(&'static str, &'static [&'static str]),
    /// Matched while walking project folders (see `pattern_scan`).
    Pattern,
    /// Installer files sitting in ~/Downloads.
    Installers,
    /// Big files in ~/Downloads untouched for a long time.
    OldDownloads,
    /// One item per iOS simulator, labelled with its device name.
    Simulators,
    /// Installed simulator runtimes (disk images managed by `simctl`).
    Runtimes,
    /// Homebrew formula versions that are no longer linked.
    BrewOld,
    /// Apps in /Applications not opened for a long time.
    UnusedApps,
    /// Old files in the per-user temp folder and app caches in /var/folders.
    UserTemp,
    /// The user's own big files that have not been modified for a long time.
    BigOld,
    /// The Windows Recycle Bin (measured and emptied through the shell).
    RecycleBin,
    /// C:\hiberfil.sys, removed by turning hibernation off.
    Hibernation,
    /// WinSxS superseded components, cleaned by DISM (estimate from DISM).
    ComponentStore,
}

struct RuleDef {
    id: &'static str,
    level: Level,
    title: [&'static str; 2],
    desc: [&'static str; 2],
    hint: &'static str,
    command: Option<&'static str>,
    find: Find,
}

const IDLE_DAYS: i64 = 30;
const OLD_DOWNLOAD_DAYS: i64 = 90;
const OLD_DOWNLOAD_MIN: u64 = 100 * 1000 * 1000;
const MIN_RULE_SIZE: u64 = 1000 * 1000;

use Find::*;
use Level::*;

/// (Tests use files of a few megabytes.)
pub const BIG_OLD_MIN: u64 = if cfg!(test) { 4 * 1024 * 1024 } else { 500 * 1000 * 1000 };
/// The sizes the user can choose from, in megabytes. Nothing lower: the tree
/// only holds files of a few megabytes and more.
pub const BIG_OLD_LEVELS: [u64; 6] = [50, 100, 250, 500, 1000, 2000];

fn big_old_hint(min: u64) -> &'static str {
    match min / 1_000_000 {
        50 => "> 50 MB",
        100 => "> 100 MB",
        250 => "> 250 MB",
        500 => "> 500 MB",
        1000 => "> 1 GB",
        2000 => "> 2 GB",
        _ => "",
    }
}
const BIG_OLD_DAYS: i64 = 180;
const BIG_OLD_MAX: usize = 200;

/// Last in both tables, so a file another rule already covers stays there.
const BIG_OLD_RULE: RuleDef = RuleDef {
    id: "big-old",
    level: Review,
    title: ["ไฟล์ใหญ่ที่ไม่ได้แก้ไขนาน", "Large files not modified for a long time"],
    desc: [
        "ไฟล์ที่ใหญ่กว่าขนาดที่เลือกไว้และไม่ได้แก้ไขเกิน 6 เดือน เป็นไฟล์ของคุณเอง แอปไม่รู้ว่าเปิดดูล่าสุดเมื่อไร ตรวจทีละไฟล์ก่อนลบ",
        "Files over the size you chose that have not been modified for 6+ months. These are your own files, and the app cannot tell when one was last opened: check each before removing.",
    ],
    hint: "",
    command: None,
    find: BigOld,
};

#[cfg(not(windows))]
const RULES: &[RuleDef] = &[
    // ─── Safe: tools rebuild or re-download these on demand ───
    RuleDef {
        id: "npm",
        level: Safe,
        title: ["แคช npm", "npm cache"],
        desc: [
            "แพ็กเกจที่ npm ดาวน์โหลดเก็บไว้ ลบได้ npm จะโหลดใหม่เมื่อจำเป็น",
            "Packages npm downloaded before. npm fetches them again when needed.",
        ],
        hint: "~/.npm",
        command: Some("npm cache clean --force"),
        find: Paths(&[".npm/_cacache", ".npm/_npx", ".npm/_logs", ".npm/_prebuilds"]),
    },
    RuleDef {
        id: "js-build",
        level: Safe,
        title: ["ไฟล์ build ของ Next.js / Turbo", "Next.js & Turbo build output"],
        desc: [
            "โฟลเดอร์ .next .turbo .nuxt .svelte-kit .parcel-cache ในโปรเจค สร้างใหม่ทุกครั้งที่ build/dev",
            ".next, .turbo, .nuxt, .svelte-kit and .parcel-cache folders. Rebuilt on the next build or dev run.",
        ],
        hint: "*/.next, .turbo",
        command: None,
        find: Pattern,
    },
    RuleDef {
        id: "yarn-pnpm-bun",
        level: Safe,
        title: ["แคช Yarn / pnpm / Bun", "Yarn, pnpm & Bun caches"],
        desc: [
            "ที่เก็บแพ็กเกจกลางของ Yarn, pnpm และ Bun ลบแล้วจะดาวน์โหลดใหม่ตอนติดตั้ง",
            "Shared package stores. Re-downloaded on the next install.",
        ],
        hint: "~/Library/Caches/Yarn, ~/Library/pnpm/store",
        command: Some("yarn cache clean; pnpm store prune"),
        find: Paths(&[
            "Library/Caches/Yarn",
            ".yarn/berry/cache",
            ".cache/yarn",
            "Library/pnpm/store",
            ".pnpm-store",
            ".local/share/pnpm/store",
            ".bun/install/cache",
        ]),
    },
    RuleDef {
        id: "rust-target",
        level: Safe,
        title: ["ไฟล์ build ของ Rust (target)", "Rust build output (target/)"],
        desc: [
            "โฟลเดอร์ target ข้างไฟล์ Cargo.toml สร้างใหม่ได้ด้วย cargo build (ครั้งแรกจะช้าหน่อย)",
            "target/ folders next to Cargo.toml. cargo build recreates them (the first build is slower).",
        ],
        hint: "*/target",
        command: Some("cargo clean"),
        find: Pattern,
    },
    RuleDef {
        id: "cargo",
        level: Safe,
        title: ["แคช Cargo", "Cargo registry cache"],
        desc: [
            "crate ที่ Cargo ดาวน์โหลดและแตกไฟล์ไว้ โหลดใหม่อัตโนมัติตอน build",
            "Downloaded and unpacked crates. Fetched again on the next build.",
        ],
        hint: "~/.cargo/registry",
        command: None,
        find: Paths(&[".cargo/registry/cache", ".cargo/registry/src", ".cargo/git/checkouts"]),
    },
    RuleDef {
        id: "gradle",
        level: Safe,
        title: ["แคช Gradle", "Gradle caches"],
        desc: [
            "ไลบรารีและ Gradle wrapper ที่ดาวน์โหลดไว้ build ครั้งถัดไปจะโหลดใหม่",
            "Downloaded libraries and Gradle wrappers. The next build downloads them again.",
        ],
        hint: "~/.gradle",
        command: None,
        find: Paths(&[".gradle/caches", ".gradle/wrapper/dists", ".gradle/daemon", ".gradle/native", ".gradle/.tmp"]),
    },
    RuleDef {
        id: "maven",
        level: Safe,
        title: ["แคช Maven", "Maven repository"],
        desc: ["ไลบรารี Java ที่ Maven ดาวน์โหลดไว้", "Java libraries downloaded by Maven."],
        hint: "~/.m2/repository",
        command: None,
        find: Paths(&[".m2/repository"]),
    },
    RuleDef {
        id: "xcode-derived",
        level: Safe,
        title: ["Xcode DerivedData", "Xcode DerivedData"],
        desc: [
            "ไฟล์ build ชั่วคราวและ index ของ Xcode สร้างใหม่ตอนเปิดโปรเจค",
            "Xcode's intermediate build files and indexes. Recreated when you open a project.",
        ],
        hint: "~/Library/Developer/Xcode/DerivedData",
        command: None,
        find: Paths(&["Library/Developer/Xcode/DerivedData"]),
    },
    RuleDef {
        id: "xcode-support",
        level: Safe,
        title: ["ข้อมูลอุปกรณ์ของ Xcode และแคช Simulator", "Xcode device support & simulator caches"],
        desc: [
            "สัญลักษณ์ดีบักของ iOS แต่ละเวอร์ชัน และแคชของ Simulator Xcode คัดลอกใหม่เมื่อเสียบเครื่อง",
            "Debug symbols per iOS version and simulator caches. Xcode copies them again when a device connects.",
        ],
        hint: "~/Library/Developer/Xcode/iOS DeviceSupport",
        command: None,
        find: Paths(&[
            "Library/Developer/Xcode/iOS DeviceSupport",
            "Library/Developer/Xcode/watchOS DeviceSupport",
            "Library/Developer/Xcode/tvOS DeviceSupport",
            "Library/Developer/Xcode/visionOS DeviceSupport",
            "Library/Developer/CoreSimulator/Caches",
        ]),
    },
    RuleDef {
        id: "sim-dyld",
        level: Safe,
        title: ["แคช dyld ของ Simulator", "Simulator dyld caches"],
        desc: [
            "ไลบรารีที่ Simulator เตรียมไว้ให้เปิดเร็ว สร้างใหม่เองตอนเปิด Simulator ครั้งถัดไป เป็นไฟล์ของระบบ จึงต้องใส่รหัสผ่านเครื่อง",
            "Libraries prepared so simulators start fast. Rebuilt the next time a simulator boots. System-owned, so your Mac password is needed.",
        ],
        hint: "/Library/Developer/CoreSimulator/Caches",
        command: None,
        find: Paths(&["/Library/Developer/CoreSimulator/Caches"]),
    },
    RuleDef {
        id: "brew-old",
        level: Safe,
        title: ["Homebrew เวอร์ชันเก่า", "Old Homebrew versions"],
        desc: [
            "เวอร์ชันเก่าของโปรแกรมที่อัปเดตแล้วแต่ยังค้างอยู่ ตัวที่ใช้งานจริงไม่ถูกแตะ",
            "Older versions left behind after upgrades. The versions in use are not touched.",
        ],
        hint: "/opt/homebrew/Cellar/*/<old>",
        command: Some("brew cleanup --prune=all"),
        find: BrewOld,
    },
    RuleDef {
        id: "user-temp",
        level: Safe,
        title: ["ไฟล์ชั่วคราวและแคชของระบบ", "Temporary files & system caches"],
        desc: [
            "ไฟล์ชั่วคราวเก่ากว่า 3 วัน และแคชของแอปใน /private/var/folders (ข้ามของ Apple)",
            "Temporary files older than 3 days and app caches in /private/var/folders (Apple's are skipped).",
        ],
        hint: "/private/var/folders/…/T, …/C",
        command: None,
        find: UserTemp,
    },
    RuleDef {
        id: "homebrew",
        level: Safe,
        title: ["แคช Homebrew", "Homebrew cache"],
        desc: [
            "ไฟล์ติดตั้งที่ Homebrew ดาวน์โหลดไว้ โปรแกรมที่ติดตั้งแล้วไม่ได้รับผลกระทบ",
            "Downloaded bottles and source archives. Installed formulae are not affected.",
        ],
        hint: "~/Library/Caches/Homebrew",
        command: Some("brew cleanup --prune=all"),
        find: Paths(&["Library/Caches/Homebrew"]),
    },
    RuleDef {
        id: "python",
        level: Safe,
        title: ["แคช pip / uv / Poetry", "pip, uv & Poetry caches"],
        desc: [
            "แพ็กเกจ Python ที่ดาวน์โหลดไว้ ไม่กระทบ virtualenv ที่ติดตั้งแล้ว",
            "Downloaded Python packages. Existing virtualenvs keep working.",
        ],
        hint: "~/.cache/uv, ~/Library/Caches/pip",
        command: Some("uv cache clean; pip cache purge"),
        find: Paths(&[
            "Library/Caches/pip",
            ".cache/pip",
            ".cache/uv",
            "Library/Caches/pypoetry/cache",
            "Library/Caches/pypoetry/artifacts",
        ]),
    },
    RuleDef {
        id: "browsers",
        level: Safe,
        title: ["เบราว์เซอร์ทดสอบ (Puppeteer / Playwright)", "Puppeteer & Playwright browsers"],
        desc: [
            "Chrome/Firefox ที่เครื่องมือทดสอบดาวน์โหลดมา ติดตั้งใหม่ได้ด้วยคำสั่ง install",
            "Browsers downloaded by test tools. Reinstall with their install command.",
        ],
        hint: "~/.cache/puppeteer, ~/Library/Caches/ms-playwright",
        command: Some("npx playwright install"),
        find: Paths(&[".cache/puppeteer", "Library/Caches/ms-playwright", ".cache/ms-playwright", "Library/Caches/Cypress"]),
    },
    RuleDef {
        id: "lang-caches",
        level: Safe,
        title: ["แคช Go / Composer / CocoaPods", "Go, Composer & CocoaPods caches"],
        desc: ["แคชคอมไพล์และแพ็กเกจที่โหลดใหม่ได้", "Build and package caches that are fetched again."],
        hint: "~/Library/Caches/go-build, composer, CocoaPods",
        command: Some("go clean -cache"),
        find: Paths(&[
            "Library/Caches/go-build",
            "Library/Caches/composer",
            ".composer/cache",
            ".cache/composer",
            "Library/Caches/CocoaPods",
        ]),
    },
    RuleDef {
        id: "xctest",
        level: Safe,
        title: ["สำเนา Simulator ที่ Xcode ใช้เทสต์", "Xcode test device clones"],
        desc: [
            "Simulator ที่ Xcode โคลนไว้รันเทสต์แบบขนาน สร้างใหม่ทุกครั้งที่รันเทสต์",
            "Simulator clones Xcode makes for parallel testing. Recreated on the next test run.",
        ],
        hint: "~/Library/Developer/XCTestDevices",
        command: None,
        find: Paths(&["Library/Developer/XCTestDevices"]),
    },
    RuleDef {
        id: "mobile-build",
        level: Safe,
        title: ["ไฟล์ build ของ Flutter / Android / Swift", "Flutter, Android & Swift build output"],
        desc: [
            "โฟลเดอร์ build, .dart_tool, .gradle, .cxx และ .build ในโปรเจค สร้างใหม่ตอน build",
            "build, .dart_tool, .gradle, .cxx and .build folders in projects. Rebuilt on the next build.",
        ],
        hint: "*/build, .dart_tool, .gradle",
        command: Some("flutter clean"),
        find: Pattern,
    },
    RuleDef {
        id: "app-web-caches",
        level: Safe,
        title: ["แคชของเบราว์เซอร์และแอป Electron", "Browser & Electron app caches"],
        desc: [
            "แคชหน้าเว็บ โค้ด และกราฟิกของ Chrome, Edge, VS Code, Slack, Claude ฯลฯ ไม่กระทบรหัสผ่าน ประวัติ หรือการตั้งค่า",
            "Web, code and GPU caches of Chrome, Edge, VS Code, Slack, Claude and others. Passwords, history and settings are untouched.",
        ],
        hint: "~/Library/Application Support/*/Cache",
        command: None,
        find: Paths(&[
            "Library/Application Support/*/Cache",
            "Library/Application Support/*/Code Cache",
            "Library/Application Support/*/GPUCache",
            "Library/Application Support/*/DawnCache",
            "Library/Application Support/*/DawnGraphiteCache",
            "Library/Application Support/*/DawnWebGPUCache",
            "Library/Application Support/*/GraphiteDawnCache",
            "Library/Application Support/*/CachedData",
            "Library/Application Support/*/CachedExtensionVSIXs",
            "Library/Application Support/*/Service Worker/CacheStorage",
            "Library/Application Support/Google/Chrome/*/Service Worker/CacheStorage",
            "Library/Application Support/Google/Chrome/*/Code Cache",
            "Library/Application Support/Google/Chrome/*/GPUCache",
            "Library/Application Support/Google/Chrome/component_crx_cache",
            "Library/Application Support/Google/Chrome/extensions_crx_cache",
            "Library/Application Support/Microsoft Edge/*/Service Worker/CacheStorage",
            "Library/Application Support/Microsoft Edge/*/Code Cache",
            "Library/Application Support/Microsoft Edge/*/GPUCache",
            "Library/Application Support/BraveSoftware/Brave-Browser/*/Service Worker/CacheStorage",
            "Library/Application Support/BraveSoftware/Brave-Browser/*/Code Cache",
            "Library/Application Support/BraveSoftware/Brave-Browser/*/GPUCache",
        ]),
    },
    RuleDef {
        id: "logs",
        level: Safe,
        title: ["ไฟล์ล็อกของแอป", "App logs"],
        desc: ["ล็อกที่แอปต่าง ๆ เขียนทิ้งไว้", "Log files written by apps."],
        hint: "~/Library/Logs",
        command: None,
        find: Paths(&["Library/Logs", "Library/Application Support/Code/logs", "Library/Application Support/Cursor/logs"]),
    },
    RuleDef {
        id: "app-caches",
        level: Safe,
        title: ["แคชของแอปอื่น ๆ", "Other app caches"],
        desc: [
            "แคชของแอปทั่วไปใน ~/Library/Caches แอปจะสร้างใหม่เอง (ข้ามของ Apple)",
            "General app caches. Apps rebuild them (Apple's own caches are skipped).",
        ],
        hint: "~/Library/Caches",
        command: None,
        find: ChildrenOf("Library/Caches", &["com.apple.", "CloudKit", "FamilyCircle", "GeoServices"]),
    },
    // ─── Review: real data the user might still want ───
    RuleDef {
        id: "simulators",
        level: Review,
        title: ["iOS Simulator", "iOS simulators"],
        desc: [
            "เครื่องจำลอง iPhone/iPad แต่ละเครื่อง พร้อมแอปและข้อมูลข้างใน ลบเครื่องที่ไม่ใช้ได้ Xcode สร้างใหม่ได้",
            "Each simulated iPhone/iPad with its apps and data. Remove the ones you do not use; Xcode can create them again.",
        ],
        hint: "~/Library/Developer/CoreSimulator/Devices",
        command: Some("xcrun simctl delete unavailable"),
        find: Simulators,
    },
    RuleDef {
        id: "sim-runtimes",
        level: Review,
        title: ["ระบบปฏิบัติการของ Simulator", "Simulator runtimes"],
        desc: [
            "iOS / tvOS / watchOS ที่ใช้รันเครื่องจำลอง ลบเวอร์ชันที่ไม่ใช้แล้ว ถ้าต้องการอีก Xcode ดาวน์โหลดใหม่ได้ (ไฟล์ใหญ่) Simulator ที่ใช้เวอร์ชันนั้นจะใช้ไม่ได้",
            "The iOS / tvOS / watchOS versions simulators run on. Remove ones you no longer need; Xcode can download them again (large). Simulators using them stop working.",
        ],
        hint: "xcrun simctl runtime list",
        command: Some("xcrun simctl runtime delete <id>"),
        find: Runtimes,
    },
    RuleDef {
        id: "unused-apps",
        level: Review,
        title: ["แอปที่ไม่ได้เปิดเกิน 90 วัน", "Apps not opened in 90 days"],
        desc: [
            "แอปใน /Applications ที่ไม่ได้เปิดมานาน จะถูกย้ายไปถังขยะเสมอ กู้คืนได้ ตรวจว่าไม่ต้องใช้แล้วก่อน",
            "Apps in /Applications you have not opened for a long time. Always moved to the Trash, so you can restore them.",
        ],
        hint: "/Applications",
        command: None,
        find: UnusedApps,
    },
    RuleDef {
        id: "audio-library",
        level: Review,
        title: ["คลังเสียงของ GarageBand / Logic", "GarageBand & Logic sound library"],
        desc: [
            "เสียงเครื่องดนตรีและ loop ถ้าไม่ได้ทำเพลงลบได้ แอปจะดาวน์โหลดใหม่เมื่อต้องใช้ ต้องใส่รหัสผ่านเครื่อง",
            "Instrument sounds and loops. Safe to remove if you do not make music; the apps download them again. Needs your Mac password.",
        ],
        hint: "/Library/Application Support/GarageBand",
        command: None,
        find: Paths(&[
            "/Library/Application Support/GarageBand",
            "/Library/Application Support/Logic",
            "/Library/Audio/Apple Loops",
        ]),
    },
    RuleDef {
        id: "android",
        level: Review,
        title: ["Android emulator และ system image", "Android emulators & system images"],
        desc: [
            "เครื่องจำลองและอิมเมจระบบ Android ลบแล้วต้องดาวน์โหลดใหม่ผ่าน Android Studio ถ้าจะใช้อีก",
            "Emulator disks and system images. Download again from Android Studio if you need them.",
        ],
        hint: "~/.android/avd, ~/Library/Android/sdk/system-images",
        command: None,
        find: Paths(&["Library/Android/sdk/system-images", ".android/avd", ".android/cache"]),
    },
    RuleDef {
        id: "ollama",
        level: Review,
        title: ["โมเดล AI ของ Ollama", "Ollama models"],
        desc: [
            "โมเดลภาษาที่ดาวน์โหลดไว้ ถ้าจะลบบางตัวให้ใช้ ollama rm <ชื่อโมเดล>",
            "Downloaded language models. To remove just one, use ollama rm <model>.",
        ],
        hint: "~/.ollama/models",
        command: Some("ollama list   # then: ollama rm <model>"),
        find: Paths(&[".ollama/models"]),
    },
    RuleDef {
        id: "ai-models",
        level: Review,
        title: ["โมเดล AI อื่น ๆ (Hugging Face / LM Studio / Chrome)", "Other AI models (Hugging Face, LM Studio, Chrome)"],
        desc: [
            "โมเดลและ dataset ที่ดาวน์โหลดไว้ รวมถึงโมเดล AI ในเครื่องของ Chrome โหลดใหม่ได้แต่ไฟล์ใหญ่",
            "Downloaded models and datasets, including Chrome's on-device AI model. Re-downloadable, but large.",
        ],
        hint: "~/.cache/huggingface, ~/.lmstudio/models",
        command: None,
        find: Paths(&[
            ".cache/huggingface",
            ".lmstudio/models",
            ".cache/lm-studio/models",
            ".cache/torch",
            ".cache/whisper",
            "Library/Application Support/Google/Chrome/OptGuideOnDeviceModel",
        ]),
    },
    RuleDef {
        id: "claude-vm",
        level: Review,
        title: ["อิมเมจเครื่องเสมือนของ Claude", "Claude desktop VM image"],
        desc: [
            "ระบบที่แอป Claude ใช้รันงานแบบ agent ลบได้ แอปจะดาวน์โหลดใหม่ตอนใช้ครั้งถัดไป",
            "The VM the Claude app uses for agent tasks. The app downloads it again the next time it is needed.",
        ],
        hint: "~/Library/Application Support/Claude/vm_bundles",
        command: None,
        find: Paths(&["Library/Application Support/Claude/vm_bundles"]),
    },
    RuleDef {
        id: "line",
        level: Review,
        title: ["แคชรูปและไฟล์ของ LINE", "LINE media cache"],
        desc: [
            "รูป วิดีโอ และไฟล์ในแชตที่เคยเปิด ลบได้ แต่ไฟล์เก่าที่หมดอายุบนเซิร์ฟเวอร์แล้วจะเปิดไม่ได้อีก",
            "Photos, videos and files from chats you opened. Old ones that expired on LINE's servers cannot be opened again.",
        ],
        hint: "~/Library/Group Containers/…line.mac/…/Caches",
        command: None,
        find: Paths(&["Library/Group Containers/*.jp.naver.line.mac/Real/Library/Data/Caches"]),
    },
    RuleDef {
        id: "docker",
        level: Review,
        title: ["ดิสก์ของ Docker", "Docker disk image"],
        desc: [
            "เก็บ image, container และ volume ทั้งหมดของ Docker แนะนำใช้ docker system prune แทนการลบไฟล์",
            "Holds all Docker images, containers and volumes. Prefer docker system prune over deleting it.",
        ],
        hint: "~/Library/Containers/com.docker.docker",
        command: Some("docker system prune -a"),
        find: Paths(&["Library/Containers/com.docker.docker/Data/vms"]),
    },
    RuleDef {
        id: "idle-deps",
        level: Review,
        title: ["node_modules / Pods ในโปรเจคที่ไม่ได้แตะ", "node_modules & Pods in idle projects"],
        desc: [
            "โปรเจคที่ไม่มีไฟล์ถูกแก้เกิน 30 วัน ลบได้แล้วสั่ง npm install / pod install ใหม่เมื่อกลับมาทำ",
            "Projects with no edits for 30+ days. Run npm install / pod install again when you come back.",
        ],
        hint: "*/node_modules, */Pods",
        command: None,
        find: Pattern,
    },
    RuleDef {
        id: "idle-venv",
        level: Review,
        title: ["Python virtualenv ในโปรเจคที่ไม่ได้แตะ", "Python virtualenvs in idle projects"],
        desc: [
            "โฟลเดอร์ .venv / venv ของโปรเจคที่ไม่ได้แก้เกิน 30 วัน สร้างใหม่ได้จาก requirements",
            ".venv / venv folders in projects idle for 30+ days. Recreate from requirements.",
        ],
        hint: "*/.venv",
        command: None,
        find: Pattern,
    },
    RuleDef {
        id: "worktrees",
        level: Review,
        title: ["git worktree ที่ Claude Code สร้างไว้", "Claude Code worktrees"],
        desc: [
            "สำเนาโปรเจคที่ใช้ทำงานคู่ขนาน ตรวจว่า merge/push งานแล้วก่อนลบ",
            "Parallel working copies. Make sure their work is merged or pushed first.",
        ],
        hint: "*/.claude/worktrees",
        command: Some("git worktree prune"),
        find: Pattern,
    },
    RuleDef {
        id: "xcode-archives",
        level: Review,
        title: ["Xcode Archives", "Xcode Archives"],
        desc: [
            "แอปที่ archive ไว้ตอนส่ง store เก็บไว้ถ้ายังต้องใช้ dSYM ดู crash",
            "Archived app builds. Keep the ones whose dSYMs you need for crash reports.",
        ],
        hint: "~/Library/Developer/Xcode/Archives",
        command: None,
        find: Paths(&["Library/Developer/Xcode/Archives"]),
    },
    RuleDef {
        id: "ios-backups",
        level: Review,
        title: ["แบ็กอัป iPhone / iPad", "iPhone & iPad backups"],
        desc: [
            "แบ็กอัปเครื่องที่ทำผ่าน Finder ลบเฉพาะเครื่องที่ไม่ใช้แล้ว",
            "Device backups made with Finder. Remove only devices you no longer use.",
        ],
        hint: "~/Library/Application Support/MobileSync/Backup",
        command: None,
        find: ChildrenOf("Library/Application Support/MobileSync/Backup", &[]),
    },
    RuleDef {
        id: "installers",
        level: Review,
        title: ["ไฟล์ติดตั้งใน Downloads", "Installers in Downloads"],
        desc: [
            "ไฟล์ .dmg .pkg .iso .xip ที่ติดตั้งเสร็จแล้วส่วนใหญ่ไม่ต้องเก็บ",
            ".dmg, .pkg, .iso and .xip files. Usually not needed once installed.",
        ],
        hint: "~/Downloads/*.dmg, *.pkg",
        command: None,
        find: Installers,
    },
    RuleDef {
        id: "old-downloads",
        level: Review,
        title: ["ไฟล์ใหญ่เก่า ๆ ใน Downloads", "Large old downloads"],
        desc: [
            "ไฟล์เกิน 100 MB ที่ไม่ได้แตะเกิน 90 วัน",
            "Files over 100 MB untouched for 90+ days.",
        ],
        hint: "~/Downloads",
        command: None,
        find: OldDownloads,
    },
    RuleDef {
        id: "dot-cache",
        level: Review,
        title: ["แคชอื่น ๆ ใน ~/.cache", "Other caches in ~/.cache"],
        desc: [
            "แคชของเครื่องมือ command line ส่วนใหญ่ลบได้ แต่บางตัวเก็บข้อมูลที่โหลดนาน",
            "Command-line tool caches. Mostly disposable, but some take long to rebuild.",
        ],
        hint: "~/.cache",
        command: None,
        find: ChildrenOf(".cache", &[]),
    },
    RuleDef {
        id: "trash",
        level: Review,
        title: ["ถังขยะ", "Trash"],
        desc: [
            "ไฟล์ที่ย้ายลงถังขยะยังกินพื้นที่อยู่จนกว่าจะล้างถัง",
            "Trashed files still use space until the Trash is emptied.",
        ],
        hint: "~/.Trash",
        command: None,
        find: ChildrenOf(".Trash", &[".DS_Store"]),
    },
    BIG_OLD_RULE,
];

/// Windows: same ideas, Windows locations. Paths with a leading `/` are
/// relative to the system drive.
#[cfg(windows)]
const RULES: &[RuleDef] = &[
    // ─── Safe ───
    RuleDef {
        id: "npm",
        level: Safe,
        title: ["แคช npm", "npm cache"],
        desc: [
            "แพ็กเกจที่ npm ดาวน์โหลดเก็บไว้ ลบได้ npm จะโหลดใหม่เมื่อจำเป็น",
            "Packages npm downloaded before. npm fetches them again when needed.",
        ],
        hint: "%LOCALAPPDATA%\\npm-cache",
        command: Some("npm cache clean --force"),
        find: Paths(&["AppData/Local/npm-cache/_cacache", "AppData/Local/npm-cache/_npx", "AppData/Local/npm-cache/_logs"]),
    },
    RuleDef {
        id: "js-build",
        level: Safe,
        title: ["ไฟล์ build ของ Next.js / Turbo", "Next.js & Turbo build output"],
        desc: [
            "โฟลเดอร์ .next .turbo .nuxt .svelte-kit .parcel-cache ในโปรเจค สร้างใหม่ทุกครั้งที่ build/dev",
            ".next, .turbo, .nuxt, .svelte-kit and .parcel-cache folders. Rebuilt on the next build or dev run.",
        ],
        hint: "*\\.next, .turbo",
        command: None,
        find: Pattern,
    },
    RuleDef {
        id: "yarn-pnpm-bun",
        level: Safe,
        title: ["แคช Yarn / pnpm / Bun", "Yarn, pnpm & Bun caches"],
        desc: [
            "ที่เก็บแพ็กเกจกลางของ Yarn, pnpm และ Bun ลบแล้วจะดาวน์โหลดใหม่ตอนติดตั้ง",
            "Shared package stores. Re-downloaded on the next install.",
        ],
        hint: "%LOCALAPPDATA%\\Yarn, pnpm",
        command: Some("yarn cache clean; pnpm store prune"),
        find: Paths(&["AppData/Local/Yarn/Cache", "AppData/Local/pnpm/store", "AppData/Local/pnpm-cache", ".bun/install/cache"]),
    },
    RuleDef {
        id: "rust-target",
        level: Safe,
        title: ["ไฟล์ build ของ Rust (target)", "Rust build output (target\\)"],
        desc: [
            "โฟลเดอร์ target ข้างไฟล์ Cargo.toml สร้างใหม่ได้ด้วย cargo build",
            "target folders next to Cargo.toml. cargo build recreates them.",
        ],
        hint: "*\\target",
        command: Some("cargo clean"),
        find: Pattern,
    },
    RuleDef {
        id: "cargo",
        level: Safe,
        title: ["แคช Cargo", "Cargo registry cache"],
        desc: ["crate ที่ Cargo ดาวน์โหลดไว้ โหลดใหม่อัตโนมัติ", "Downloaded crates. Fetched again on the next build."],
        hint: "%USERPROFILE%\\.cargo\\registry",
        command: None,
        find: Paths(&[".cargo/registry/cache", ".cargo/registry/src", ".cargo/git/checkouts"]),
    },
    RuleDef {
        id: "gradle",
        level: Safe,
        title: ["แคช Gradle", "Gradle caches"],
        desc: ["ไลบรารีและ Gradle wrapper ที่ดาวน์โหลดไว้", "Downloaded libraries and Gradle wrappers."],
        hint: "%USERPROFILE%\\.gradle",
        command: None,
        find: Paths(&[".gradle/caches", ".gradle/wrapper/dists", ".gradle/daemon", ".gradle/native"]),
    },
    RuleDef {
        id: "nuget-maven",
        level: Safe,
        title: ["แคช NuGet / Maven", "NuGet & Maven caches"],
        desc: ["แพ็กเกจ .NET และ Java ที่ดาวน์โหลดไว้ โหลดใหม่ตอน build", ".NET and Java packages. Downloaded again on the next build."],
        hint: "%USERPROFILE%\\.nuget\\packages",
        command: Some("dotnet nuget locals all --clear"),
        find: Paths(&[".nuget/packages", "AppData/Local/NuGet/v3-cache", "AppData/Local/NuGet/Cache", ".m2/repository"]),
    },
    RuleDef {
        id: "mobile-build",
        level: Safe,
        title: ["ไฟล์ build ของ Flutter / Android", "Flutter & Android build output"],
        desc: [
            "โฟลเดอร์ build, .dart_tool, .gradle และ .cxx ในโปรเจค สร้างใหม่ตอน build",
            "build, .dart_tool, .gradle and .cxx folders in projects. Rebuilt on the next build.",
        ],
        hint: "*\\build, .dart_tool",
        command: Some("flutter clean"),
        find: Pattern,
    },
    RuleDef {
        id: "python",
        level: Safe,
        title: ["แคช pip / uv / Poetry", "pip, uv & Poetry caches"],
        desc: ["แพ็กเกจ Python ที่ดาวน์โหลดไว้ ไม่กระทบ virtualenv", "Downloaded Python packages. Existing virtualenvs keep working."],
        hint: "%LOCALAPPDATA%\\pip\\Cache",
        command: Some("uv cache clean; pip cache purge"),
        find: Paths(&["AppData/Local/pip/Cache", "AppData/Local/uv/cache", "AppData/Local/pypoetry/Cache/cache"]),
    },
    RuleDef {
        id: "browsers",
        level: Safe,
        title: ["เบราว์เซอร์ทดสอบ (Puppeteer / Playwright)", "Puppeteer & Playwright browsers"],
        desc: ["Chrome/Firefox ที่เครื่องมือทดสอบดาวน์โหลดมา", "Browsers downloaded by test tools."],
        hint: "%LOCALAPPDATA%\\ms-playwright",
        command: Some("npx playwright install"),
        find: Paths(&[".cache/puppeteer", "AppData/Local/ms-playwright"]),
    },
    RuleDef {
        id: "app-web-caches",
        level: Safe,
        title: ["แคชของเบราว์เซอร์และแอป Electron", "Browser & Electron app caches"],
        desc: [
            "แคชหน้าเว็บ โค้ด และกราฟิกของ Chrome, Edge, VS Code, Discord, Teams ฯลฯ ไม่กระทบรหัสผ่าน ประวัติ หรือการตั้งค่า",
            "Web, code and GPU caches of Chrome, Edge, VS Code, Discord, Teams and others. Passwords, history and settings are untouched.",
        ],
        hint: "%LOCALAPPDATA%\\…\\User Data\\*\\Cache",
        command: None,
        find: Paths(&[
            "AppData/Local/Google/Chrome/User Data/*/Cache",
            "AppData/Local/Google/Chrome/User Data/*/Code Cache",
            "AppData/Local/Google/Chrome/User Data/*/GPUCache",
            "AppData/Local/Google/Chrome/User Data/*/Service Worker/CacheStorage",
            "AppData/Local/Microsoft/Edge/User Data/*/Cache",
            "AppData/Local/Microsoft/Edge/User Data/*/Code Cache",
            "AppData/Local/Microsoft/Edge/User Data/*/GPUCache",
            "AppData/Local/Microsoft/Edge/User Data/*/Service Worker/CacheStorage",
            "AppData/Local/BraveSoftware/Brave-Browser/User Data/*/Cache",
            "AppData/Local/BraveSoftware/Brave-Browser/User Data/*/Code Cache",
            "AppData/Roaming/*/Cache",
            "AppData/Roaming/*/Code Cache",
            "AppData/Roaming/*/GPUCache",
            "AppData/Roaming/*/CachedData",
            "AppData/Roaming/*/CachedExtensionVSIXs",
            "AppData/Roaming/*/Service Worker/CacheStorage",
        ]),
    },
    RuleDef {
        id: "shader-caches",
        level: Safe,
        title: ["แคชกราฟิก (shader)", "Graphics shader caches"],
        desc: [
            "แคช shader ของ DirectX และการ์ดจอ สร้างใหม่เองตอนเปิดเกมหรือแอป",
            "DirectX and GPU driver shader caches. Rebuilt when games and apps run.",
        ],
        hint: "%LOCALAPPDATA%\\D3DSCache, NVIDIA\\DXCache",
        command: None,
        find: Paths(&[
            "AppData/Local/D3DSCache",
            "AppData/Local/NVIDIA/DXCache",
            "AppData/Local/NVIDIA/GLCache",
            "AppData/Local/AMD/DxCache",
            "AppData/Local/AMD/GLCache",
        ]),
    },
    RuleDef {
        id: "user-temp",
        level: Safe,
        title: ["ไฟล์ชั่วคราว (Temp)", "Temporary files"],
        desc: [
            "ไฟล์ใน Temp ที่เก่ากว่า 3 วัน โปรแกรมที่ติดตั้งหรือทำงานเสร็จแล้วทิ้งไว้",
            "Files in Temp older than 3 days, left behind by installers and apps.",
        ],
        hint: "%LOCALAPPDATA%\\Temp",
        command: None,
        find: UserTemp,
    },
    RuleDef {
        id: "crash-reports",
        level: Safe,
        title: ["รายงานข้อขัดข้องและ crash dump", "Crash reports & dumps"],
        desc: [
            "ไฟล์ที่ Windows และแอปบันทึกไว้ตอนโปรแกรมค้างหรือปิดเอง ไม่จำเป็นต่อการใช้งาน",
            "Files Windows and apps saved when something crashed. Not needed to run anything.",
        ],
        hint: "%LOCALAPPDATA%\\CrashDumps, WER",
        command: None,
        find: Paths(&[
            "AppData/Local/CrashDumps",
            "AppData/Local/Microsoft/Windows/WER",
            "/ProgramData/Microsoft/Windows/WER/ReportArchive",
            "/ProgramData/Microsoft/Windows/WER/ReportQueue",
        ]),
    },
    RuleDef {
        id: "win-update",
        level: Safe,
        title: ["ไฟล์อัปเดต Windows ที่ดาวน์โหลดไว้", "Downloaded Windows updates"],
        desc: [
            "ไฟล์ติดตั้งอัปเดตที่ Windows ใช้เสร็จแล้ว ถ้ากำลังอัปเดตอยู่ บางไฟล์จะลบไม่ได้ ต้องกดยืนยันสิทธิ์ผู้ดูแลระบบ",
            "Update packages Windows has already installed. Some files stay locked while an update is running. Needs administrator permission.",
        ],
        hint: "C:\\Windows\\SoftwareDistribution\\Download",
        command: None,
        find: ChildrenOf("/Windows/SoftwareDistribution/Download", &[]),
    },
    RuleDef {
        id: "win-temp",
        level: Safe,
        title: ["ไฟล์ชั่วคราวของ Windows", "Windows temporary files"],
        desc: [
            "ไฟล์ใน C:\\Windows\\Temp ที่ตัวติดตั้งและบริการของระบบทิ้งไว้ ไฟล์ที่ใช้อยู่จะข้ามไปเอง",
            "Files left in C:\\Windows\\Temp by installers and system services. Files in use are skipped.",
        ],
        hint: "C:\\Windows\\Temp",
        command: None,
        find: ChildrenOf("/Windows/Temp", &[]),
    },
    RuleDef {
        id: "win-logs",
        level: Safe,
        title: ["ล็อกของ Windows Update (CBS)", "Windows servicing logs (CBS)"],
        desc: [
            "ทุกอย่างในโฟลเดอร์ล็อกการติดตั้งอัปเดต ยกเว้น CBS.log ที่ใช้อยู่และล็อกเก่าที่ Windows เก็บไว้ (CbsPersist_…) ต้องใช้สิทธิ์ผู้ดูแลระบบ",
            "Everything in the update-servicing log folder except the live CBS.log and the logs Windows archived (CbsPersist_…). Needs administrator rights.",
        ],
        hint: "C:\\Windows\\Logs\\CBS",
        command: None,
        find: ChildrenOf("/Windows/Logs/CBS", &["CBS.log", "CbsPersist_"]),
    },
    RuleDef {
        id: "winsxs",
        level: Safe,
        title: ["ส่วนประกอบเก่าของ Windows (WinSxS)", "Old Windows components (WinSxS)"],
        desc: [
            "ล้างไฟล์ระบบรุ่นเก่าที่ถูกอัปเดตแทนแล้ว ด้วยเครื่องมือ DISM ของ Windows (ไม่ลบไฟล์เอง) ขนาดเป็นค่าประมาณจาก DISM ใช้เวลาหลายนาที อัปเดตที่ติดตั้งแล้วยังถอนได้ตามปกติ",
            "Removes superseded system components with Windows' own DISM tool (no files are deleted by hand). The size is DISM's estimate. Takes several minutes; installed updates can still be uninstalled.",
        ],
        hint: "C:\\Windows\\WinSxS — DISM /StartComponentCleanup",
        command: Some("Dism.exe /Online /Cleanup-Image /StartComponentCleanup"),
        find: ComponentStore,
    },
    RuleDef {
        id: "win-dumps",
        level: Safe,
        title: ["ไฟล์ dump ตอนเครื่องค้าง (จอฟ้า)", "System crash dumps"],
        desc: [
            "ไฟล์ที่ Windows บันทึกตอนเครื่องค้างหรือจอฟ้า ใช้วิเคราะห์ปัญหาเท่านั้น",
            "Memory dumps Windows wrote after a crash or blue screen. Only useful for diagnosing it.",
        ],
        hint: "C:\\Windows\\Minidump, MEMORY.DMP",
        command: None,
        find: Paths(&["/Windows/Minidump", "/Windows/LiveKernelReports", "/Windows/MEMORY.DMP"]),
    },
    RuleDef {
        id: "app-logs",
        level: Safe,
        title: ["ไฟล์ล็อกของ VS Code / Cursor", "VS Code & Cursor logs"],
        desc: ["ล็อกที่ editor เขียนทิ้งไว้", "Log files written by the editors."],
        hint: "%APPDATA%\\Code\\logs",
        command: None,
        find: Paths(&["AppData/Roaming/Code/logs", "AppData/Roaming/Cursor/logs"]),
    },
    // ─── Review ───
    RuleDef {
        id: "recycle-bin",
        level: Review,
        title: ["ถังรีไซเคิล", "Recycle Bin"],
        desc: [
            "ไฟล์ที่ลบไปแล้วยังกินพื้นที่อยู่จนกว่าจะล้างถัง ล้างแล้วกู้คืนไม่ได้",
            "Deleted files still use space until the bin is emptied. Emptying cannot be undone.",
        ],
        hint: "$Recycle.Bin",
        command: Some("Clear-RecycleBin -Force"),
        find: RecycleBin,
    },
    RuleDef {
        id: "windows-old",
        level: Review,
        title: ["Windows เวอร์ชันก่อน (Windows.old)", "Previous Windows installation (Windows.old)"],
        desc: [
            "สำเนา Windows เดิมที่เก็บไว้หลังอัปเกรด ใช้สำหรับย้อนกลับเวอร์ชัน (Windows ลบเองหลัง 10 วัน) ถ้าเครื่องใช้งานได้ดีแล้วลบได้ ลบแล้วย้อนกลับไม่ได้",
            "The old Windows kept after an upgrade so you can roll back (Windows removes it after 10 days). Safe to remove once the new version works; rollback is no longer possible afterwards.",
        ],
        hint: "C:\\Windows.old, $Windows.~BT",
        command: None,
        find: Paths(&["/Windows.old", "/$Windows.~BT", "/$Windows.~WS", "/$WinREAgent"]),
    },
    RuleDef {
        id: "delivery-opt",
        level: Review,
        title: ["แคชการส่งอัปเดต (Delivery Optimization)", "Delivery Optimization cache"],
        desc: [
            "ไฟล์อัปเดตที่ Windows เก็บไว้แบ่งให้เครื่องอื่น ลบได้ ล้างด้วยคำสั่งของ Windows เอง",
            "Update files Windows keeps to share with other PCs. Removed with Windows' own command.",
        ],
        hint: "Delivery Optimization",
        command: Some("Delete-DeliveryOptimizationCache -Force"),
        find: Paths(&["/Windows/ServiceProfiles/NetworkService/AppData/Local/Microsoft/Windows/DeliveryOptimization/Cache"]),
    },
    RuleDef {
        id: "patch-cache",
        level: Review,
        title: ["แคชสำรองของแพตช์ ($PatchCache$)", "Patch baseline cache ($PatchCache$)"],
        desc: [
            "สำเนาไฟล์ต้นฉบับที่ Windows Installer เก็บไว้ตอนลงแพตช์ ลบได้ แต่ถ้าจะถอนแพตช์บางตัวทีหลังอาจต้องใช้ไฟล์ติดตั้งเดิม",
            "Original files Windows Installer keeps when patching. Removable, but uninstalling some patches later may ask for the original installer.",
        ],
        hint: "C:\\Windows\\Installer\\$PatchCache$",
        command: None,
        find: Paths(&["/Windows/Installer/$PatchCache$"]),
    },
    RuleDef {
        id: "hibernation",
        level: Review,
        title: ["ไฟล์ไฮเบอร์เนต (hiberfil.sys)", "Hibernation file (hiberfil.sys)"],
        desc: [
            "พื้นที่ที่ Windows จองไว้สำหรับโหมด Hibernate และ Fast Startup ถ้าปิด จะได้พื้นที่คืน แต่เปิดเครื่องจากปิดสนิทช้าลงเล็กน้อย เปิดกลับได้ด้วย powercfg /hibernate on",
            "Space Windows reserves for Hibernate and Fast Startup. Turning it off frees the space; cold boots get slightly slower. Undo with powercfg /hibernate on.",
        ],
        hint: "C:\\hiberfil.sys",
        command: Some("powercfg /hibernate off"),
        find: Hibernation,
    },
    RuleDef {
        id: "android",
        level: Review,
        title: ["Android emulator และ system image", "Android emulators & system images"],
        desc: [
            "เครื่องจำลองและอิมเมจระบบ Android ถ้าจะใช้อีกต้องดาวน์โหลดใหม่ผ่าน Android Studio",
            "Emulator disks and system images. Download again from Android Studio if you need them.",
        ],
        hint: "%USERPROFILE%\\.android\\avd",
        command: None,
        find: Paths(&["AppData/Local/Android/Sdk/system-images", ".android/avd", ".android/cache"]),
    },
    RuleDef {
        id: "ollama",
        level: Review,
        title: ["โมเดล AI ของ Ollama", "Ollama models"],
        desc: ["โมเดลภาษาที่ดาวน์โหลดไว้ ถ้าจะลบบางตัวให้ใช้ ollama rm", "Downloaded language models. To remove just one, use ollama rm."],
        hint: "%USERPROFILE%\\.ollama\\models",
        command: Some("ollama list   # then: ollama rm <model>"),
        find: Paths(&[".ollama/models"]),
    },
    RuleDef {
        id: "ai-models",
        level: Review,
        title: ["โมเดล AI อื่น ๆ (Hugging Face / LM Studio)", "Other AI models (Hugging Face, LM Studio)"],
        desc: ["โมเดลและ dataset ที่ดาวน์โหลดไว้ โหลดใหม่ได้แต่ไฟล์ใหญ่", "Downloaded models and datasets. Re-downloadable, but large."],
        hint: "%USERPROFILE%\\.cache\\huggingface",
        command: None,
        find: Paths(&[".cache/huggingface", ".lmstudio/models"]),
    },
    RuleDef {
        id: "docker",
        level: Review,
        title: ["ดิสก์ของ Docker", "Docker disk image"],
        desc: [
            "เก็บ image, container และ volume ทั้งหมดของ Docker แนะนำใช้ docker system prune แทนการลบไฟล์",
            "Holds all Docker images, containers and volumes. Prefer docker system prune over deleting it.",
        ],
        hint: "%LOCALAPPDATA%\\Docker\\wsl",
        command: Some("docker system prune -a"),
        find: Paths(&["AppData/Local/Docker/wsl"]),
    },
    RuleDef {
        id: "idle-deps",
        level: Review,
        title: ["node_modules ในโปรเจคที่ไม่ได้แตะ", "node_modules in idle projects"],
        desc: [
            "โปรเจคที่ไม่มีไฟล์ถูกแก้เกิน 30 วัน ลบได้แล้วสั่ง npm install ใหม่เมื่อกลับมาทำ",
            "Projects with no edits for 30+ days. Run npm install again when you come back.",
        ],
        hint: "*\\node_modules",
        command: None,
        find: Pattern,
    },
    RuleDef {
        id: "idle-venv",
        level: Review,
        title: ["Python virtualenv ในโปรเจคที่ไม่ได้แตะ", "Python virtualenvs in idle projects"],
        desc: [
            "โฟลเดอร์ .venv / venv ของโปรเจคที่ไม่ได้แก้เกิน 30 วัน สร้างใหม่ได้จาก requirements",
            ".venv / venv folders in projects idle for 30+ days. Recreate from requirements.",
        ],
        hint: "*\\.venv",
        command: None,
        find: Pattern,
    },
    RuleDef {
        id: "worktrees",
        level: Review,
        title: ["git worktree ที่ Claude Code สร้างไว้", "Claude Code worktrees"],
        desc: ["สำเนาโปรเจคที่ใช้ทำงานคู่ขนาน ตรวจว่า merge/push แล้วก่อนลบ", "Parallel working copies. Make sure their work is merged or pushed first."],
        hint: "*\\.claude\\worktrees",
        command: Some("git worktree prune"),
        find: Pattern,
    },
    RuleDef {
        id: "installers",
        level: Review,
        title: ["ไฟล์ติดตั้งใน Downloads", "Installers in Downloads"],
        desc: ["ไฟล์ .exe .msi .iso ที่ติดตั้งเสร็จแล้วส่วนใหญ่ไม่ต้องเก็บ", ".exe, .msi and .iso files. Usually not needed once installed."],
        hint: "Downloads\\*.exe, *.msi",
        command: None,
        find: Installers,
    },
    RuleDef {
        id: "old-downloads",
        level: Review,
        title: ["ไฟล์ใหญ่เก่า ๆ ใน Downloads", "Large old downloads"],
        desc: ["ไฟล์เกิน 100 MB ที่ไม่ได้แตะเกิน 90 วัน", "Files over 100 MB untouched for 90+ days."],
        hint: "Downloads",
        command: None,
        find: OldDownloads,
    },
    RuleDef {
        id: "dot-cache",
        level: Review,
        title: ["แคชอื่น ๆ ใน .cache", "Other caches in .cache"],
        desc: ["แคชของเครื่องมือ command line ส่วนใหญ่ลบได้", "Command-line tool caches. Mostly disposable."],
        hint: "%USERPROFILE%\\.cache",
        command: None,
        find: ChildrenOf(".cache", &[]),
    },
    BIG_OLD_RULE,
];

const JS_BUILD: &[&str] = &[".next", ".turbo", ".nuxt", ".svelte-kit", ".parcel-cache", ".angular"];
/// Folders that do not count as "recent work" when deciding if a project is idle.
const NOT_ACTIVITY: &[&str] = &[
    "node_modules", ".git", ".next", ".turbo", ".nuxt", "target", ".venv", "venv", "dist", "build", ".cache",
    "Pods", ".dart_tool", ".gradle", ".build", ".cxx",
];
const INSTALLER_EXT: &[&str] = &["dmg", "pkg", "iso", "xip", "mpkg", "msi", "exe", "msix", "appx"];

#[derive(Serialize, Clone, Debug)]
pub struct Item {
    /// Tree node id, or `VIRTUAL + n` for things outside the scanned tree.
    pub id: u32,
    pub path: String,
    /// Friendlier name than the path, when we know one (e.g. "iPhone 17 · iOS 26.3").
    pub label: Option<String>,
    pub size: u64,
    pub files: u64,
    pub newest: i64,
    /// Last time an app or runtime was used (unix seconds, 0 = unknown).
    pub last_used: Option<i64>,
    /// Simulators that depend on a runtime.
    pub sims: Option<u32>,
    /// For a duplicate: the identical file that stays.
    pub keep: Option<String>,
    pub action: Action,
}

/// How an item is removed.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Action {
    /// Trash or delete as the user chose.
    Remove,
    /// Already in the Trash: deleted for good, since moving it there again frees nothing.
    Erase,
    /// Owned by another user (root): deleted with the admin password.
    Admin,
    /// Apps always go to the Trash through Finder, which asks for a password if needed.
    Finder,
    /// Run a tool that knows how to remove it.
    Command { argv: Vec<String> },
    /// Empty the Windows Recycle Bin.
    EmptyRecycleBin,
    /// Run a tool as administrator (UAC on Windows, password on macOS).
    AdminCommand { argv: Vec<String> },
}

/// Ids at or above this are not tree nodes.
pub const VIRTUAL: u32 = 0xF000_0000;

#[derive(Serialize, Clone, Debug)]
pub struct Recommendation {
    pub id: &'static str,
    pub level: Level,
    pub title_th: &'static str,
    pub title_en: &'static str,
    pub desc_th: &'static str,
    pub desc_en: &'static str,
    pub hint: &'static str,
    pub command: Option<&'static str>,
    pub size: u64,
    pub items: Vec<Item>,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Last time anything in the project changed, ignoring generated folders.
fn activity(tree: &Tree, project: u32) -> i64 {
    let n = tree.node(project);
    let mut t = n.own_newest;
    for &c in &n.children {
        let cn = tree.node(c);
        if cn.is_removed() || NOT_ACTIVITY.contains(&&*cn.name) {
            continue;
        }
        t = t.max(cn.newest);
    }
    t
}

/// Inside a folder such as ~/.vscode, ~/.bun or ~/.local. What is there was
/// installed for a tool to run, so "nobody has edited it" says nothing.
fn in_hidden_folder(tree: &Tree, id: u32) -> bool {
    tree.ancestors(id).take_while(|&a| a != tree.home_id && a != 0).any(|a| tree.node(a).name.starts_with('.'))
}

/// Walk project folders (outside ~/Library) once and collect pattern hits.
fn pattern_scan(tree: &Tree) -> HashMap<&'static str, Vec<u32>> {
    let mut hits: HashMap<&'static str, Vec<u32>> = HashMap::new();
    let idle_before = now() - IDLE_DAYS * 86400;
    let at_home = tree.root == tree.home || tree.home_id != 0;
    let mut stack: Vec<u32> = vec![tree.home_id];
    while let Some(id) = stack.pop() {
        let node = tree.node(id);
        if id != tree.home_id {
            let name = &*node.name;
            let parent = tree.node(node.parent);
            let pflags = parent.flags;
            use crate::tree::flag;
            if name == "worktrees" && &*parent.name == ".claude" {
                for &c in &node.children {
                    if !tree.node(c).is_file() {
                        hits.entry("worktrees").or_default().push(c);
                    }
                }
                continue;
            }
            if JS_BUILD.contains(&name) && pflags & flag::PKG_JSON != 0 {
                hits.entry("js-build").or_default().push(id);
                continue;
            }
            if name == "target" && pflags & flag::CARGO != 0 {
                hits.entry("rust-target").or_default().push(id);
                continue;
            }
            let mobile_build = ((name == "build" || name == ".dart_tool") && pflags & flag::PUBSPEC != 0)
                || (matches!(name, "build" | ".gradle" | ".cxx") && pflags & flag::GRADLE != 0)
                || (name == ".build" && pflags & flag::SWIFTPM != 0);
            if mobile_build {
                hits.entry("mobile-build").or_default().push(id);
                continue;
            }
            let deps = (name == "node_modules" && pflags & flag::PKG_JSON != 0)
                || (name == "Pods" && pflags & flag::PODFILE != 0);
            if deps || name == "node_modules" {
                if deps && activity(tree, node.parent) < idle_before && !in_hidden_folder(tree, id) {
                    hits.entry("idle-deps").or_default().push(id);
                }
                continue;
            }
            if node.flags & flag::PYVENV != 0 {
                if activity(tree, node.parent) < idle_before && !in_hidden_folder(tree, id) {
                    hits.entry("idle-venv").or_default().push(id);
                }
                continue;
            }
            if name == ".git" {
                continue;
            }
            if at_home && node.parent == tree.home_id && matches!(name, "Library" | ".Trash") {
                continue;
            }
        }
        for &c in &node.children {
            let cn = tree.node(c);
            if !cn.is_file() && !cn.is_removed() {
                stack.push(c);
            }
        }
    }
    hits
}

fn downloads(tree: &Tree, installers: bool) -> Vec<u32> {
    let Some(dl) = tree.lookup("Downloads") else { return vec![] };
    let old_before = now() - OLD_DOWNLOAD_DAYS * 86400;
    let mut out = Vec::new();
    let mut stack = vec![(dl, 0u8)];
    while let Some((id, depth)) = stack.pop() {
        for &c in &tree.node(id).children {
            let n = tree.node(c);
            if n.is_removed() {
                continue;
            }
            if !n.is_file() {
                // Look one level into sub-folders too.
                if depth < 1 {
                    stack.push((c, depth + 1));
                }
                continue;
            }
            let ext = n.name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
            let is_installer = INSTALLER_EXT.contains(&ext.as_str());
            let wanted = if installers {
                is_installer
            } else {
                !is_installer && n.size >= OLD_DOWNLOAD_MIN && n.newest < old_before
            };
            if wanted {
                out.push(c);
            }
        }
    }
    out
}

/// Folders that are one thing to the user (a photo library, an app, a virtual
/// machine): a file inside is never offered on its own.
pub(crate) const PACKAGE_EXT: &[&str] = &[
    "app", "photoslibrary", "fcpbundle", "imovielibrary", "tvlibrary", "musiclibrary", "aplibrary", "logicx", "band",
    "sparsebundle", "vmwarevm", "pvm", "utm", "parallels", "bundle", "framework", "xcarchive", "lrdata", "lrlibrary",
    "dvdmedia", "theater", "backupbundle", "rtfd", "key", "pages", "numbers",
];

/// The user's own files that the tree keeps as nodes (4 MiB and up): below
/// home (or the scanned folder / other disk), outside Library, hidden folders,
/// trash, package folders and code projects.
pub(crate) fn user_files(tree: &Tree) -> Vec<u32> {
    let at_home = tree.root == tree.home || tree.home_id != 0;
    let start = tree.home_id;
    let mut out = Vec::new();
    let mut stack = vec![start];
    while let Some(id) = stack.pop() {
        for &c in &tree.node(id).children {
            let n = tree.node(c);
            if n.is_removed() {
                continue;
            }
            if n.is_file() {
                if !n.name.starts_with('.') {
                    out.push(c);
                }
                continue;
            }
            let name = &*n.name;
            let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
            let skip = name.starts_with('.')
                || name.starts_with('$')
                || PACKAGE_EXT.contains(&ext.as_str())
                || n.flags & (crate::tree::flag::PROJECT | crate::tree::flag::PYVENV) != 0
                || matches!(name, "node_modules" | "System Volume Information")
                || (at_home && id == start && matches!(name, "Library" | "AppData" | "Applications"));
            if !skip {
                stack.push(c);
            }
        }
    }
    out
}

/// The biggest of the user's files that are at least `min` bytes and were
/// last modified before `before`. What the user excluded takes no place among them.
fn big_old(tree: &Tree, min: u64, before: i64, cap: usize, excluded: &List) -> Vec<u32> {
    let mut v: Vec<u32> = user_files(tree)
        .into_iter()
        .filter(|&c| {
            let n = tree.node(c);
            n.size >= min && n.newest > 0 && n.newest < before && !excluded.covers(&tree.path(c))
        })
        .collect();
    v.sort_by_key(|&c| std::cmp::Reverse(tree.node(c).size));
    v.truncate(cap);
    v
}

/// Expand a home-relative path whose segments may be `*`.
fn glob(tree: &Tree, pattern: &str) -> Vec<u32> {
    if let Some(below_root) = pattern.strip_prefix('/') {
        // Relative to `/` on macOS, to the system drive on Windows.
        let path = crate::scan::system_root().join(below_root);
        return tree.lookup_abs(&path).into_iter().collect();
    }
    let mut cur = vec![tree.home_id];
    for seg in pattern.split('/').filter(|s| !s.is_empty()) {
        let mut next = Vec::new();
        for id in cur {
            for &c in &tree.node(id).children {
                let n = tree.node(c);
                if n.is_removed() {
                    continue;
                }
                let ok = if seg == "*" {
                    !n.is_file()
                } else if let Some(suffix) = seg.strip_prefix('*') {
                    n.name.ends_with(suffix)
                } else {
                    &*n.name == seg
                };
                if ok {
                    next.push(c);
                }
            }
        }
        cur = next;
    }
    cur
}

/// Read one string value from a small XML property list.
fn plist_string(xml: &str, key: &str) -> Option<String> {
    let at = xml.find(&format!("<key>{key}</key>"))?;
    let rest = &xml[at..];
    let start = rest.find("<string>")? + "<string>".len();
    let end = rest[start..].find("</string>")?;
    Some(rest[start..start + end].to_string())
}

fn simulators(tree: &Tree, labels: &mut HashMap<u32, String>) -> Vec<u32> {
    let Some(dir) = tree.lookup("Library/Developer/CoreSimulator/Devices") else { return vec![] };
    let mut out = Vec::new();
    for &c in &tree.node(dir).children {
        let n = tree.node(c);
        if n.is_file() || n.is_removed() {
            continue;
        }
        let plist = std::fs::read_to_string(tree.path(c).join("device.plist")).unwrap_or_default();
        if let Some(name) = plist_string(&plist, "name") {
            let runtime = plist_string(&plist, "runtime")
                .and_then(|r| r.rsplit('.').next().map(|v| v.replacen('-', " ", 1).replace('-', ".")))
                .unwrap_or_default();
            labels.insert(c, if runtime.is_empty() { name } else { format!("{name} · {runtime}") });
        }
        out.push(c);
    }
    out
}

fn brew_old(tree: &Tree) -> Vec<u32> {
    let prefix = std::path::Path::new("/opt/homebrew");
    let Some(cellar) = tree.lookup_abs(&prefix.join("Cellar")) else { return vec![] };
    let mut out = Vec::new();
    for &f in &tree.node(cellar).children {
        let formula = &*tree.node(f).name;
        // opt/<formula> points at the version in use; everything else is old.
        let Ok(target) = std::fs::read_link(prefix.join("opt").join(formula)) else { continue };
        let Some(current) = target.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        for &v in &tree.node(f).children {
            let n = tree.node(v);
            if !n.is_file() && *n.name != *current {
                out.push(v);
            }
        }
    }
    out
}

const UNUSED_APP_DAYS: i64 = 90;
const UNUSED_APP_MIN: u64 = 20 * 1000 * 1000;

fn unused_apps(tree: &Tree, sys: &SysInfo, last_used: &mut HashMap<u32, i64>) -> Vec<u32> {
    let before = now() - UNUSED_APP_DAYS * 86400;
    let mut out = Vec::new();
    for (app, &t) in &sys.app_last_used {
        let Some(id) = tree.lookup_abs(app) else { continue };
        if t < before && tree.node(id).size >= UNUSED_APP_MIN {
            last_used.insert(id, t);
            out.push(id);
        }
    }
    out
}

const TEMP_DAYS: i64 = 3;

/// Nothing in it changed since `before`, and it was already there then. An
/// archive unpacked today keeps the dates its files had when it was packed,
/// so those dates alone do not make it old.
fn stale(tree: &Tree, id: u32, before: i64) -> bool {
    tree.node(id).newest < before && std::fs::symlink_metadata(tree.path(id)).is_ok_and(|md| arrived(&md) < before)
}

/// When the item itself was put where it is, or last touched there. A program
/// cannot set this back on macOS, unlike the date of creation.
#[cfg(unix)]
fn arrived(md: &std::fs::Metadata) -> i64 {
    std::os::unix::fs::MetadataExt::ctime(md)
}

#[cfg(windows)]
fn arrived(md: &std::fs::Metadata) -> i64 {
    md.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(windows)]
fn user_temp(tree: &Tree) -> Vec<u32> {
    let before = now() - TEMP_DAYS * 86400;
    match tree.lookup("AppData/Local/Temp") {
        Some(t) => tree.node(t).children.iter().copied().filter(|&c| stale(tree, c, before)).collect(),
        None => vec![],
    }
}

#[cfg(not(windows))]
fn user_temp(tree: &Tree) -> Vec<u32> {
    let Some(dir) = crate::scan::user_var_dir() else { return vec![] };
    let before = now() - TEMP_DAYS * 86400;
    let mut out = Vec::new();
    if let Some(t) = tree.lookup_abs(&dir.join("T")) {
        out.extend(tree.node(t).children.iter().copied().filter(|&c| stale(tree, c, before)));
    }
    if let Some(c) = tree.lookup_abs(&dir.join("C")) {
        out.extend(tree.node(c).children.iter().copied().filter(|&k| !tree.node(k).name.starts_with("com.apple.")));
    }
    out
}

/// Removal that needs more than deleting files.
fn special_action(rule: &str, path: &std::path::Path) -> Option<Action> {
    let p = path.display().to_string();
    match rule {
        // Owned by TrustedInstaller: take ownership, grant Administrators, then delete.
        // These paths never contain spaces, so no quoting survives cmd and PowerShell.
        "windows-old" => Some(Action::AdminCommand {
            argv: vec![
                "cmd.exe".into(),
                "/c".into(),
                format!(
                    "takeown /F {p} /R /A /D Y >nul && icacls {p} /grant *S-1-5-32-544:F /T /C /Q >nul && rd /S /Q {p}"
                ),
            ],
        }),
        "delivery-opt" => Some(Action::AdminCommand {
            argv: ["powershell", "-NoProfile", "-Command", "Delete-DeliveryOptimizationCache -Force"].map(String::from).to_vec(),
        }),
        _ => None,
    }
}

/// Size of C:\hiberfil.sys. Read from the drive's listing, since the file
/// itself cannot be opened while Windows runs.
fn hiberfil_size() -> Option<u64> {
    let root = crate::scan::system_root();
    std::fs::read_dir(&root)
        .ok()?
        .flatten()
        .find(|e| e.file_name().eq_ignore_ascii_case("hiberfil.sys"))
        .and_then(|e| e.metadata().ok())
        .map(|m| m.len())
        .filter(|&n| n > 0)
}

/// Windows: anything outside the user's profile needs elevation to delete.
#[cfg(windows)]
fn owned_by_me(tree: &Tree, path: &std::path::Path) -> bool {
    path.starts_with(&tree.home)
}

#[cfg(unix)]
fn owned_by_me(_tree: &Tree, path: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let uid = unsafe { libc::getuid() };
    std::fs::symlink_metadata(path).map(|m| m.uid() == uid).unwrap_or(true)
}

/// `big_min`: the smallest file, in bytes, that counts as a large old file.
/// The rest of what is `excluded` is still in the result: see `hold_back`.
pub fn recommend(tree: &Tree, sys: &SysInfo, big_min: u64, excluded: &List) -> Vec<Recommendation> {
    let hits = pattern_scan(tree);
    let mut claimed: HashSet<u32> = HashSet::new();
    let mut claimed_below: HashSet<u32> = HashSet::new();
    let mut out = Vec::new();
    let mut labels: HashMap<u32, String> = HashMap::new();
    let mut last_used: HashMap<u32, i64> = HashMap::new();
    // Never suggest the folder this program is running from (e.g. a Rust
    // project's target/ holding the freshly built app).
    let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    let holds_me = |id: u32| me.as_ref().is_some_and(|m| m.starts_with(tree.path(id)));

    for def in RULES {
        // On another disk only project build output and idle dependencies
        // are recognised. The other rules describe places in the home folder
        // and the system, and must not fire on a look-alike folder there.
        if tree.volume && !matches!(def.find, Pattern) {
            continue;
        }
        let candidates: Vec<u32> = match &def.find {
            Paths(ps) => ps.iter().flat_map(|p| glob(tree, p)).collect(),
            ChildrenOf(p, skip) => match glob(tree, p).into_iter().next() {
                Some(dir) => tree
                    .node(dir)
                    .children
                    .iter()
                    .copied()
                    .filter(|&c| !skip.iter().any(|s| tree.node(c).name.starts_with(s)))
                    .collect(),
                None => vec![],
            },
            Pattern => hits.get(def.id).cloned().unwrap_or_default(),
            Installers => downloads(tree, true),
            OldDownloads => downloads(tree, false),
            Simulators => simulators(tree, &mut labels),
            BrewOld => brew_old(tree),
            UnusedApps => unused_apps(tree, sys, &mut last_used),
            UserTemp => user_temp(tree),
            BigOld => big_old(tree, big_min, now() - BIG_OLD_DAYS * 86400, BIG_OLD_MAX, excluded),
            Runtimes | RecycleBin | Hibernation | ComponentStore => vec![],
        };

        let mut items = Vec::new();
        if matches!(def.find, RecycleBin) {
            if let Some((size, count)) = crate::disk::recycle_bin() {
                items.push(Item {
                    id: VIRTUAL + 0x0800_0000,
                    path: "$Recycle.Bin".into(),
                    label: None,
                    size,
                    files: count,
                    newest: 0,
                    last_used: None,
                    sims: None,
                    keep: None,
                    action: Action::EmptyRecycleBin,
                });
            }
        }
        if let (ComponentStore, Some(cs)) = (&def.find, &sys.component_store) {
            if cs.estimate() > 0 {
                items.push(Item {
                    id: VIRTUAL + 0x0800_0002,
                    path: crate::scan::system_root().join("Windows").join("WinSxS").display().to_string(),
                    label: Some(format!("DISM /StartComponentCleanup · {} pkgs", cs.reclaimable_packages)),
                    size: cs.estimate(),
                    files: 0,
                    newest: 0,
                    last_used: None,
                    sims: None,
                    keep: None,
                    action: Action::AdminCommand {
                        argv: ["Dism.exe", "/Online", "/Cleanup-Image", "/StartComponentCleanup", "/Quiet"].map(String::from).to_vec(),
                    },
                });
            }
        }
        if matches!(def.find, Hibernation) {
            if let Some(size) = hiberfil_size() {
                items.push(Item {
                    id: VIRTUAL + 0x0800_0001,
                    path: crate::scan::system_root().join("hiberfil.sys").display().to_string(),
                    label: None,
                    size,
                    files: 1,
                    newest: 0,
                    last_used: None,
                    sims: None,
                    keep: None,
                    action: Action::AdminCommand { argv: ["powercfg", "/hibernate", "off"].map(String::from).to_vec() },
                });
            }
        }
        if matches!(def.find, Runtimes) {
            for (i, r) in sys.runtimes.iter().enumerate() {
                items.push(Item {
                    id: VIRTUAL + i as u32,
                    path: r.path.display().to_string(),
                    label: Some(r.label.clone()),
                    size: r.size,
                    files: 0,
                    newest: r.last_used,
                    last_used: Some(r.last_used),
                    sims: Some(r.sims),
                    keep: None,
                    action: Action::Command {
                        argv: ["/usr/bin/xcrun", "simctl", "runtime", "delete", &r.id].map(String::from).to_vec(),
                    },
                });
            }
        }
        let mut queue = candidates;
        while let Some(c) = queue.pop() {
            let n = tree.node(c);
            if n.is_removed() || n.size == 0 || holds_me(c) {
                continue;
            }
            if claimed.contains(&c) || tree.ancestors(c).any(|a| claimed.contains(&a)) {
                continue;
            }
            if claimed_below.contains(&c) {
                // Part of this folder already belongs to a more specific rule.
                queue.extend(n.children.iter().copied());
                continue;
            }
            claimed.insert(c);
            for a in tree.ancestors(c) {
                if !claimed_below.insert(a) {
                    break;
                }
            }
            let path = tree.path(c);
            let action = if matches!(def.find, UnusedApps) {
                Action::Finder
            } else if let Some(a) = special_action(def.id, &path) {
                a
            } else if owned_by_me(tree, &path) {
                if def.id == "trash" { Action::Erase } else { Action::Remove }
            } else {
                Action::Admin
            };
            let label = labels.get(&c).cloned().or_else(|| {
                matches!(def.find, UnusedApps).then(|| n.name.trim_end_matches(".app").to_string())
            });
            items.push(Item {
                id: c,
                path: tree.display(c),
                label,
                size: n.size,
                files: n.files,
                newest: n.newest,
                last_used: last_used.get(&c).copied(),
                sims: None,
                keep: None,
                action,
            });
        }
        let size: u64 = items.iter().map(|i| i.size).sum();
        if size < MIN_RULE_SIZE {
            continue;
        }
        items.sort_by(|a, b| b.size.cmp(&a.size));
        out.push(Recommendation {
            id: def.id,
            level: def.level,
            title_th: def.title[0],
            title_en: def.title[1],
            desc_th: def.desc[0],
            desc_en: def.desc[1],
            hint: if matches!(def.find, BigOld) { big_old_hint(big_min) } else { def.hint },
            command: def.command,
            size,
            items,
        });
    }
    // Biggest first within each level, safe before review.
    out.sort_by(|a, b| {
        (a.level == Review).cmp(&(b.level == Review)).then(b.size.cmp(&a.size))
    });
    out
}

pub const DUPLICATES: &str = "duplicates";

/// Add the result of a duplicate search to the recommendations. A copy that
/// was also listed as a large old file moves here: there is a better reason
/// to remove it, and an item belongs to one recommendation only.
pub fn add_duplicates(tree: &Tree, recs: &mut Vec<Recommendation>, groups: &[crate::dupes::Group]) {
    let mut items = Vec::new();
    for g in groups {
        if tree.node(g.keep.id).is_removed() {
            continue;
        }
        for m in &g.copies {
            let n = tree.node(m.id);
            if n.is_removed() {
                continue;
            }
            items.push(Item {
                id: m.id,
                path: tree.display(m.id),
                label: None,
                size: n.size,
                files: 1,
                newest: n.newest,
                last_used: None,
                sims: None,
                keep: Some(tree.display(g.keep.id)),
                action: Action::Remove,
            });
        }
    }
    if items.is_empty() {
        return;
    }
    let ids: HashSet<u32> = items.iter().map(|it| it.id).collect();
    for r in recs.iter_mut().filter(|r| r.id == BIG_OLD_RULE.id) {
        r.items.retain(|it| !ids.contains(&it.id));
        r.size = r.items.iter().map(|it| it.size).sum();
    }
    recs.retain(|r| !r.items.is_empty());
    recs.push(Recommendation {
        id: DUPLICATES,
        level: Review,
        title_th: "ไฟล์ซ้ำ",
        title_en: "Duplicate files",
        desc_th: "ไฟล์ที่เนื้อหาเหมือนกันทุกไบต์กับอีกไฟล์หนึ่ง ใต้แต่ละรายการบอกไฟล์ที่เก็บไว้ ซึ่งไม่อยู่ในรายการนี้ บางไฟล์อาจตั้งใจมีไว้สองที่ เช่นไฟล์ประกอบของงานคนละชุด ตรวจก่อนลบ",
        desc_en: "Files whose content is byte-for-byte the same as another file. Each item names the file that stays, which is not in this list. Some copies are there on purpose, such as assets of two separate projects: check before removing.",
        hint: "",
        command: None,
        size: items.iter().map(|it| it.size).sum(),
        items,
    });
    recs.sort_by(|a, b| (a.level == Review).cmp(&(b.level == Review)).then(b.size.cmp(&a.size)));
}

pub const ACROSS: &str = "duplicates-across";

/// Files of this tree that another disk also holds, as found by a search
/// across disks. The file on the other disk is never an item. A file that is
/// already listed as a copy of a file in this tree stays there.
pub fn add_across(tree: &Tree, recs: &mut Vec<Recommendation>, groups: &[crate::dupes::Group]) {
    let listed: HashSet<u32> = recs.iter().filter(|r| r.id == DUPLICATES).flat_map(|r| &r.items).map(|it| it.id).collect();
    let mut items = Vec::new();
    for g in groups {
        for m in &g.copies {
            let n = tree.node(m.id);
            if n.is_removed() || listed.contains(&m.id) {
                continue;
            }
            items.push(Item {
                id: m.id,
                path: tree.display(m.id),
                label: None,
                size: n.size,
                files: 1,
                newest: n.newest,
                last_used: None,
                sims: None,
                keep: Some(g.keep.path.display().to_string()),
                action: Action::Remove,
            });
        }
    }
    if items.is_empty() {
        return;
    }
    let ids: HashSet<u32> = items.iter().map(|it| it.id).collect();
    for r in recs.iter_mut().filter(|r| r.id == BIG_OLD_RULE.id) {
        r.items.retain(|it| !ids.contains(&it.id));
        r.size = r.items.iter().map(|it| it.size).sum();
    }
    recs.retain(|r| !r.items.is_empty());
    recs.push(Recommendation {
        id: ACROSS,
        level: Review,
        title_th: "ไฟล์ที่มีอยู่ในดิสก์อื่นแล้ว",
        title_en: "Files another disk already holds",
        desc_th: "ไฟล์ที่เนื้อหาเหมือนกันทุกไบต์กับไฟล์ในดิสก์ที่คุณเลือกเทียบ ใต้แต่ละรายการบอกไฟล์ในดิสก์นั้น ซึ่งแอปไม่แตะ ถ้าลบ จะเหลือไฟล์นี้ในดิสก์นั้นที่เดียว ควรแน่ใจว่าดิสก์นั้นยังดีและมีสำรอง แล้วตรวจก่อนลบ",
        desc_en: "Files whose content is byte-for-byte the same as a file on the disk you compared with. Each item names the file on that disk, which this app leaves alone. Removing an item leaves that disk with the only copy: be sure the disk is sound and backed up, and check before removing.",
        hint: "",
        command: None,
        size: items.iter().map(|it| it.size).sum(),
        items,
    });
    recs.sort_by(|a, b| (a.level == Review).cmp(&(b.level == Review)).then(b.size.cmp(&a.size)));
}

/// Where an item is on the disk.
pub fn item_path(tree: &Tree, it: &Item) -> std::path::PathBuf {
    if it.id >= VIRTUAL { it.path.clone().into() } else { tree.path(it.id) }
}

/// Take out of `recs` the items that must stay, and return them in groups of
/// their own. Done last, so excluding one thing never changes what else is offered.
pub fn hold_back(tree: &Tree, recs: &mut Vec<Recommendation>, stays: impl Fn(&std::path::Path) -> bool) -> Vec<Recommendation> {
    let mut held = Vec::new();
    for r in recs.iter_mut() {
        let (out, rest): (Vec<Item>, Vec<Item>) = r.items.drain(..).partition(|it| stays(&item_path(tree, it)));
        r.items = rest;
        if !out.is_empty() {
            let size = out.iter().map(|it| it.size).sum();
            r.size -= size;
            held.push(Recommendation { size, items: out, ..r.clone() });
        }
    }
    recs.retain(|r| r.size >= MIN_RULE_SIZE);
    recs.sort_by(|a, b| (a.level == Review).cmp(&(b.level == Review)).then(b.size.cmp(&a.size)));
    held
}

/// Files a duplicate search may read: the user's own files that no other
/// recommendation already covers (alone or inside a folder it lists).
pub fn duplicate_candidates<'a>(tree: &Tree, recs: impl IntoIterator<Item = &'a Recommendation>) -> Vec<u32> {
    let taken: HashSet<u32> = recs
        .into_iter()
        .filter(|r| r.id != BIG_OLD_RULE.id && r.id != DUPLICATES && r.id != ACROSS)
        .flat_map(|r| &r.items)
        .map(|it| it.id)
        .collect();
    user_files(tree)
        .into_iter()
        .filter(|&c| !taken.contains(&c) && !tree.ancestors(c).any(|a| taken.contains(&a)) && (cfg!(windows) || owned_by_me(tree, &tree.path(c))))
        .collect()
}

/// node id -> (recommendation index, level) for every item.
pub fn item_index(recs: &[Recommendation]) -> HashMap<u32, (usize, Level)> {
    let mut m = HashMap::new();
    for (i, r) in recs.iter().enumerate() {
        for it in &r.items {
            m.insert(it.id, (i, r.level));
        }
    }
    m
}

/// For every folder holding items: (safe bytes, review bytes) inside it, so
/// the treemap can show how much of a folder can be reclaimed.
pub fn containers(tree: &Tree, recs: &[Recommendation]) -> HashMap<u32, [u64; 2]> {
    let mut m: HashMap<u32, [u64; 2]> = HashMap::new();
    for r in recs {
        let k = if r.level == Safe { 0 } else { 1 };
        for it in r.items.iter().filter(|it| it.id < VIRTUAL) {
            for a in tree.ancestors(it.id) {
                m.entry(a).or_default()[k] += it.size;
            }
        }
    }
    m
}

#[cfg(test)]
pub(crate) mod fixtures {
    use std::path::{Path, PathBuf};

    /// A fresh folder under the system temp folder.
    pub fn temp(tag: &str) -> PathBuf {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("puri-{tag}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // (On Windows that would be a \\?\ path, which nothing else here uses.)
        if cfg!(windows) { dir } else { std::fs::canonicalize(&dir).unwrap() }
    }

    /// A file big enough to be a node of its own (over `BIG_FILE`), filled
    /// with `fill`, last modified `days` ago.
    pub fn big(path: &Path, fill: u8, days: u64) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![fill; 5 * 1024 * 1024]).unwrap();
        age(path, days);
    }

    pub fn age(path: &Path, days: u64) {
        let t = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86400);
        std::fs::File::options().write(true).open(path).unwrap().set_modified(t).unwrap();
    }

    pub fn scan(root: &Path) -> crate::tree::Tree {
        crate::scan::scan(Some(root), false, root, &crate::scan::Progress::default()).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;

    #[test]
    fn big_old_offers_only_the_users_own_old_files() {
        let root = temp("bigold");
        big(&root.join("Movies/old.mov"), 1, 400);
        big(&root.join("Movies/new.mov"), 2, 3);
        big(&root.join("Library/Caches/old.bin"), 3, 400);
        big(&root.join(".hidden/old.bin"), 4, 400);
        big(&root.join(".Trash/old.mov"), 5, 400);
        big(&root.join("Pictures/Photos Library.photoslibrary/originals/old.heic"), 6, 400);
        big(&root.join("Dev/app/assets/old.bin"), 7, 400);
        std::fs::write(root.join("Dev/app/package.json"), "{}").unwrap();
        big(&root.join("Documents/sub/deep/old.zip"), 8, 400);
        let tree = scan(&root);
        let before = now() - 180 * 86400;
        let none = List::default();
        let mut names: Vec<String> = big_old(&tree, 4 * 1024 * 1024, before, 50, &none).iter().map(|&c| tree.rel(c)).collect();
        names.sort();
        assert_eq!(names, ["Documents/sub/deep/old.zip", "Movies/old.mov"]);
        // The threshold and the cap both apply.
        assert!(big_old(&tree, 50 * 1024 * 1024, before, 50, &none).is_empty());
        let first = big_old(&tree, 4 * 1024 * 1024, before, 1, &none);
        assert_eq!(first.len(), 1);
        // An excluded file does not use up the cap: the next one takes its place.
        let entry = |c| crate::exclude::Entry { path: tree.path(c).display().to_string(), added: 0 };
        let next = big_old(&tree, 4 * 1024 * 1024, before, 1, &List { entries: vec![entry(first[0])] });
        assert!(next.len() == 1 && next != first);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_another_rule_covers_is_not_offered_twice() {
        let root = temp("bigold2");
        big(&root.join("Downloads/setup.dmg"), 1, 400);
        big(&root.join("Movies/old.mov"), 2, 400);
        let tree = scan(&root);
        let recs = recommend(&tree, &SysInfo::default(), BIG_OLD_MIN, &List::default());
        let of = |rule: &str| -> Vec<String> {
            recs.iter().filter(|r| r.id == rule).flat_map(|r| &r.items).map(|it| tree.rel(it.id)).collect()
        };
        assert_eq!(of("installers"), ["Downloads/setup.dmg"]);
        assert_eq!(of("big-old"), ["Movies/old.mov"]);
        assert!(recs.iter().find(|r| r.id == "big-old").is_some_and(|r| r.level == Review));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// What `rule` offers in `root`, relative to it.
    fn offered(root: &std::path::Path, rule: &str) -> Vec<String> {
        let tree = scan(root);
        let recs = recommend(&tree, &SysInfo::default(), BIG_OLD_MIN, &List::default());
        let mut names: Vec<String> =
            recs.iter().filter(|r| r.id == rule).flat_map(|r| &r.items).map(|it| tree.rel(it.id)).collect();
        names.sort();
        names
    }

    #[test]
    fn what_an_installed_tool_needs_is_not_an_idle_project() {
        let root = temp("idle-tools");
        // An editor extension, a globally installed package and a Python tool:
        // nobody edits these, and the tool stops working without them.
        for dir in [".vscode/extensions/x-1.0", ".bun/install/global", "Dev/old-site"] {
            big(&root.join(dir).join("node_modules/lib/index.node"), 1, 100);
            std::fs::write(root.join(dir).join("package.json"), "{}").unwrap();
            age(&root.join(dir).join("package.json"), 100);
        }
        for dir in [".local/pipx/venvs/black", "Dev/old-script/.venv"] {
            big(&root.join(dir).join("lib/big.so"), 2, 100);
            std::fs::write(root.join(dir).join("pyvenv.cfg"), "").unwrap();
            age(&root.join(dir).join("pyvenv.cfg"), 100);
        }
        assert_eq!(offered(&root, "idle-deps"), ["Dev/old-site/node_modules"]);
        assert_eq!(offered(&root, "idle-venv"), ["Dev/old-script/.venv"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn something_unpacked_today_is_not_old_whatever_its_files_say() {
        let root = temp("stale");
        big(&root.join("unpacked/photo.bin"), 1, 400);
        big(&root.join("report.bin"), 2, 400);
        let tree = scan(&root);
        let days_ago = now() - TEMP_DAYS * 86400;
        for name in ["unpacked", "report.bin"] {
            let id = tree.lookup(name).unwrap();
            assert!(tree.node(id).newest < days_ago, "its own dates are old");
            assert!(!stale(&tree, id, days_ago), "but it only just got here: {name}");
            assert!(stale(&tree, id, now() + 60), "it is old once enough time has passed: {name}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
