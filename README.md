<img src="ui/icon.png" width="96" height="96" alt="ไอคอน Puri Cleaner" align="right">

# Puri Cleaner

ดูว่าพื้นที่ในเครื่องหายไปไหน แล้วล้างสิ่งที่ลบได้อย่างปลอดภัย — สำหรับ **macOS** และ **Windows**
(See where your disk space went, and reclaim it safely — for macOS and Windows.)

![Puri Cleaner: แผนที่พื้นที่ทั้งเครื่องแยกสีตามประเภท และรายการคำแนะนำว่าอะไรลบได้อย่างปลอดภัย](docs/images/disk-map.png)

## ดาวน์โหลด (Download)

| ระบบ | ไฟล์ |
|---|---|
| **macOS** 11+ (Apple Silicon และ Intel) | [**PuriCleaner-mac.dmg**](https://github.com/purivaro/PuriCleaner/releases/latest/download/PuriCleaner-mac.dmg) |
| **Windows** 10/11 (64-bit) — ตัวติดตั้ง | [**PuriCleaner-windows-setup.exe**](https://github.com/purivaro/PuriCleaner/releases/latest/download/PuriCleaner-windows-setup.exe) |
| Windows — แบบไม่ต้องติดตั้ง (portable) | [PuriCleaner-windows-portable.zip](https://github.com/purivaro/PuriCleaner/releases/latest/download/PuriCleaner-windows-portable.zip) |
| Windows — เวอร์ชันเปิดในเบราว์เซอร์ | [PuriCleaner-web-windows.exe](https://github.com/purivaro/PuriCleaner/releases/latest/download/PuriCleaner-web-windows.exe) |

ทุกเวอร์ชันและบันทึกการเปลี่ยนแปลงอยู่ที่หน้า [Releases](https://github.com/purivaro/PuriCleaner/releases)
· [Code signing policy](#code-signing-policy) · [Privacy](#privacy)

### ติดตั้งบน Mac

1. เปิด `PuriCleaner-mac.dmg` แล้วลาก **Puri Cleaner** ไปใส่โฟลเดอร์ Applications
2. เปิดแอปได้เลย — เซ็นด้วย Developer ID และผ่านการตรวจ (notarize) ของ Apple แล้ว
3. ครั้งแรก macOS จะถามสิทธิ์เข้าถึง Desktop / Documents / Downloads ให้กดอนุญาต
4. ถ้าแอปบอกว่ามีโฟลเดอร์ที่อ่านไม่ได้ ให้กด **เปิดการตั้งค่า** แล้วเปิด Puri Cleaner ใน
   **Full Disk Access** ตัวเลขจะครบขึ้น

### ติดตั้งบน Windows

1. เปิด `PuriCleaner-windows-setup.exe` (ไม่ต้องใช้สิทธิ์ admin เลือกภาษาไทย/อังกฤษได้)
2. ถ้าขึ้นหน้าต่าง **"Windows protected your PC"** ให้กด **More info › Run anyway**
   (ขึ้นเพราะยังไม่ได้เซ็นโค้ด)
3. เปิดจากเมนู Start พิมพ์ "Puri Cleaner" — ถอนการติดตั้งได้ที่ Settings › Apps

แบบ portable: แตกไฟล์ zip แล้วเปิด `Puri Cleaner.exe`
แอปใช้ WebView2 ที่มีใน Windows 10/11 อยู่แล้ว ถ้าเครื่องไม่มี ตัวติดตั้งจะดาวน์โหลดให้

## ทำอะไรได้บ้าง

- **แผนที่พื้นที่ (treemap) ทั้งเครื่อง** แยกสีตามประเภท — เอกสารและสื่อ, โปรเจคโค้ด, SDK iOS/Android,
  โมเดล AI, แคชแพ็กเกจ, แอปพลิเคชัน, ระบบ — คลิกเพื่อเจาะเข้าไปดูข้างใน สลับเป็นมุมมอง "ตามการล้าง"
  เพื่อดูว่าแต่ละโฟลเดอร์คืนพื้นที่ได้เท่าไร
  - macOS: โฮมโฟลเดอร์, `/Applications`, `/Library`, Homebrew, ไฟล์ชั่วคราวใน `/private/var/folders`
  - Windows: โฟลเดอร์ผู้ใช้, `Program Files`, `Program Files (x86)`, `ProgramData`, `C:\Windows`
  - ส่วนที่อ่านไม่ได้หรือเป็นไฟล์ระบบ แสดงเป็นกล่องสีเทา
- **สแกนดิสก์อื่นได้** — กดชื่อดิสก์ข้างหัวข้อ "แผนที่พื้นที่" แล้วเลือกดิสก์ภายนอกหรือไดรฟ์อื่น (เช่น `D:`)
  เห็นแผนที่และพื้นที่ว่างของดิสก์นั้น · แสดงเฉพาะดิสก์ในเครื่องที่เขียนได้ ไม่รวมดิสก์เครือข่าย
  ดิสก์อ่านอย่างเดียว และดิสก์ Time Machine
- **คำแนะนำ 2 ระดับ**
  - *ลบได้ปลอดภัย* — แคชและไฟล์ build ที่เครื่องมือสร้าง/โหลดใหม่เองได้ เช่น npm, pip/uv, Gradle, NuGet,
    Xcode DerivedData, `.next`, `target/`, แคชเบราว์เซอร์และแอป Electron, ไฟล์ชั่วคราว, Homebrew เวอร์ชันเก่า,
    ไฟล์อัปเดต Windows ที่ดาวน์โหลดไว้, crash dump
  - *ดูก่อนลบ* — ข้อมูลจริงที่อาจยังต้องใช้ เช่น iOS Simulator และ runtime, Android emulator,
    แอปที่ไม่ได้เปิดเกิน 90 วัน, โมเดล Ollama / Hugging Face, `node_modules` ของโปรเจคที่ไม่ได้แตะเกิน 30 วัน,
    ไฟล์ติดตั้งใน Downloads, ถังขยะ / ถังรีไซเคิล, ไฟล์ไฮเบอร์เนตของ Windows
- **ไฟล์ใหญ่ที่ไม่ได้แก้ไขนาน** — ไฟล์ของคุณเองที่ใหญ่กว่าขนาดที่เลือก (50 MB – 2 GB ค่าเริ่มต้น 500 MB) และไม่ได้แก้ไขเกิน 6 เดือน อยู่ในกลุ่ม *ดูก่อนลบ*
  (แอปรู้เฉพาะวันที่แก้ไข ไม่รู้ว่าเปิดดูล่าสุดเมื่อไร) ไม่รวมไฟล์ใน Library, คลังรูป Photos, โปรเจคโค้ด และดิสก์อื่น
- **เทียบกับดิสก์อื่น** — หาไฟล์ที่มีอยู่ในดิสก์อีกลูกแล้ว (เช่นดิสก์สำรอง) เสนอลบเฉพาะฝั่งที่สแกนอยู่ ดิสก์อีกลูกถูกอ่านอย่างเดียว และก่อนลบแอปตรวจซ้ำว่าไฟล์ในดิสก์นั้นยังอยู่และไม่ถูกแก้
- **ค้นหาไฟล์ซ้ำ** — กด "ค้นหา" ท้ายรายการคำแนะนำหลังสแกนเสร็จ แอปเทียบเนื้อหาไฟล์ของคุณที่ใหญ่กว่า 4 MB
  ว่าเหมือนกันทุกไบต์หรือไม่ (ขนาดเท่ากัน → ตัวอย่างเนื้อหา → SHA-256 ทั้งไฟล์) แล้วแสดงสำเนาพร้อมบอกไฟล์ที่เก็บไว้
- **ลบแต่ละอย่างด้วยวิธีที่ถูกต้อง** — ย้ายไปถังขยะ (กู้คืนได้) หรือลบถาวร, ไฟล์ของระบบขอรหัสผ่าน /
  UAC ครั้งเดียว, แอปย้ายลงถังขยะเสมอ, Simulator runtime ลบผ่าน `xcrun simctl`
  หรือกด **สคริปต์** เพื่อคัดลอกคำสั่งไปอ่านและรันเองใน Terminal / PowerShell
- **รายการยกเว้น** — เปิดดูข้างในคำแนะนำแล้วกดรูปโล่ท้ายไฟล์หรือโฟลเดอร์ หรือคลิกขวาที่กล่องในแผนที่ → *ยกเว้น ไม่ต้องแนะนำอีก*
  รายการนั้นจะไม่ถูกแนะนำ ไม่นับในยอด และไม่ถูกล้างอีก แม้สแกนใหม่หรือเปิดแอปใหม่ · กด **จัดการ** ท้ายรายการคำแนะนำเพื่อดูและเลิกยกเว้น
- **ประวัติการล้าง** — ปุ่มรูปนาฬิกาบนแถบบน ดูย้อนหลังได้ว่าเมื่อไร ล้างหรือถอนอะไร ขนาดเท่าไร ย้ายไปถังขยะหรือลบถาวร
  และรายการไหนลบไม่ได้เพราะอะไร · เก็บในเครื่องนี้เท่านั้น 200 ครั้งล่าสุด ล้างประวัติได้ในหน้าเดียวกัน
- **ถอนการติดตั้งแอปแบบหมดจด (แท็บแอป)** — ทุกแอปพร้อมขนาดตัวแอป ไฟล์ที่แอปเก็บไว้ และวันที่ใช้ล่าสุด
  กดแล้วเห็นทุกไฟล์ที่จะเอาออกก่อนยืนยัน · Mac: จับไฟล์ใน Library จากรหัสแอป (bundle id) ตรงตัว ไฟล์ที่แค่ชื่อเหมือนแอป
  ไม่ติ๊กไว้ให้ · ปิดแอปให้ก่อน (ถ้ามีงานค้างจะหยุด ไม่ลบอะไร) · ทุกอย่างย้ายลงถังขยะ · มีส่วน **ไฟล์ค้างของแอปที่ลบไปแล้ว**
  · Windows: เรียกตัวถอนการติดตั้งของแอปเอง แล้วเก็บโฟลเดอร์ที่ค้างใน AppData / ProgramData
- **หน่วยความจำ** — แรมที่ใช้, ความตึงของแรม (ค่าจากระบบเอง), swap, และแอปที่เปิดอยู่เรียงตามแรม
  (รวม process ย่อยเข้ากับแอปแม่) กด **ปิดแอป** เพื่อคืนแรม — ปิดแบบปกติเหมือนกด Quit แอปที่มีงานค้างจะถามให้บันทึกก่อน
  · ไม่ปิดโปรแกรมของระบบหรือโปรแกรมเบื้องหลัง · ไม่ใช้วิธี "ล้างแคชแรม" เพราะทำให้เครื่องช้าลง
- **ผู้ช่วย AI (Claude Code)** — กด **ถาม AI** แล้วคุยถามได้ว่าโฟลเดอร์ไหนคืออะไร ลบได้ไหม ควรเก็บอะไร
  AI ดูผลสแกนผ่านเครื่องมือของแอปเอง (ภาพรวมดิสก์ · รายการในหมวด · เปิดดูโฟลเดอร์ · อ่านไฟล์อธิบายสั้น ๆ เช่น
  `package.json` `Info.plist` README ไม่เกิน 4 KB) แล้ว **เสนอรายการเป็นการ์ด** ให้คุณติ๊กเลือก — AI เลือกหรือลบเองไม่ได้
  คุณยังต้องกด **ล้างพื้นที่…** และยืนยันเองทุกครั้ง · คลิกขวาที่กล่องในแผนที่ → *ถาม AI ว่านี่คืออะไร*
  · ใช้ [Claude Code](https://claude.com/claude-code) ที่ติดตั้งและล็อกอินไว้ในเครื่อง ไม่ต้องใส่ API key
  (ยังไม่ได้ติดตั้ง แผงจะบอกคำสั่งติดตั้งให้) · ข้อมูลส่งไปที่ Anthropic ก็ต่อเมื่อเปิดแผงและกดยอมรับแล้วเท่านั้น
- **อัปเดตตัวเองได้** (ตั้งแต่ 0.7.0) — แอปตรวจหารุ่นใหม่ตอนเปิด ดาวน์โหลดไว้เบื้องหลัง แล้วขึ้นปุ่ม **อัปเดต** บนแถบบน
  กดแล้วแอปปิดและเปิดใหม่เป็นรุ่นล่าสุด · กดเลขรุ่นข้างชื่อแอปเพื่อตรวจเองหรือปิดการตรวจอัตโนมัติ
  · รุ่น 0.6.0 และเก่ากว่ายังไม่มีตัวอัปเดต ต้องดาวน์โหลดรุ่นใหม่จากหน้านี้เองหนึ่งครั้ง
  · แบบ portable และเวอร์ชันเบราว์เซอร์ไม่อัปเดตเอง (portable จะบอกว่ามีรุ่นใหม่และพาไปหน้าดาวน์โหลด)
- ไทย / English, โหมดมืด/สว่าง

### ภาพหน้าจอ

**เลือกดิสก์ที่จะสแกน** — กดชื่อดิสก์ข้างหัวข้อแผนที่พื้นที่ แล้วเลือกดิสก์ภายนอกหรือไดรฟ์อื่น

![เมนูเลือกดิสก์: Mac เครื่องนี้ และดิสก์ภายนอกพร้อมพื้นที่ว่างของแต่ละลูก](docs/images/other-disks.png)

**แท็บแอป** — ถอนการติดตั้งแบบหมดจด เห็นขนาดตัวแอป ไฟล์ที่แอปเก็บไว้ และแอปที่ไม่ได้เปิดนาน

![แท็บแอป: รายการแอปที่ติดตั้ง พร้อมขนาดและปุ่มถอนการติดตั้ง](docs/images/apps.png)

**แท็บหน่วยความจำ** — แรมที่ใช้ ความตึงของแรม และแอปที่เปิดอยู่เรียงตามแรม

![แท็บหน่วยความจำ: แรมที่ใช้ swap และแอปที่เปิดอยู่ พร้อมปุ่มปิดแอป](docs/images/memory.png)

ภาพทั้งหมดใช้ข้อมูลตัวอย่าง ไม่ใช่ข้อมูลจากเครื่องจริง (ถ่ายใหม่ด้วย `scripts/readme-screenshots.js`)

## ปลอดภัยแค่ไหน

- **การสแกนอ่านอย่างเดียว** ไม่ไปตามลิงก์ (symlink / junction) และไม่นับดิสก์อิมเมจที่ mount อยู่ข้างใน
- **ไม่ดาวน์โหลดไฟล์จาก iCloud / OneDrive** — ไฟล์ที่ไม่ได้อยู่ในเครื่องจะถูกข้าม
- ขนาดนับจาก **พื้นที่ที่ใช้บนดิสก์จริง** ไม่ใช่ขนาดไฟล์ และนับ hard link ครั้งเดียว
  (บน Mac ตัวเลขตรงกับ `du` ทุกไบต์ บน Windows ไม่นับ WinSxS ซ้ำ)
- **ลบได้เฉพาะสิ่งที่แอปแนะนำเอง** — ฝั่ง Rust ตรวจซ้ำว่าเป็นรายการในคำแนะนำปัจจุบัน
  และไม่ใช่โฟลเดอร์ต้นทาง (โฮม, /Library, Program Files ฯลฯ) ไม่รับพาธอิสระจากหน้าจอ
- **สิ่งที่ยกเว้นไว้ไม่ถูกล้าง** — ครอบคลุมทุกอย่างข้างในและโฟลเดอร์ที่ครอบอยู่ ฝั่ง Rust ตรวจซ้ำก่อนลบแต่ละรายการ
  ใช้กับสคริปต์ รายการที่ AI เสนอ และไฟล์ค้างของแอปที่ถอนด้วย · ถ้าอ่านไฟล์รายการยกเว้นไม่ได้ แอปจะไม่แนะนำและไม่ลบอะไรจนกว่าจะแก้
  · แอปจำจากตำแหน่ง ย้ายหรือเปลี่ยนชื่อแล้วต้องยกเว้นใหม่ · การกด **ถอนการติดตั้ง** ที่แท็บแอปยังเอาตัวแอปออกตามที่สั่ง
  และบน Windows ตัวถอนการติดตั้งของแอปนั้นเป็นผู้ลบไฟล์ของตัวเอง
- **ไฟล์ซ้ำ: เหลืออย่างน้อยหนึ่งไฟล์เสมอ** — ไฟล์ที่เก็บไว้ไม่อยู่ในรายการให้ติ๊ก และก่อนลบสำเนาแต่ละไฟล์
  ฝั่ง Rust ตรวจอีกครั้งว่าไฟล์ที่เก็บไว้ยังอยู่ ทั้งสองไฟล์ไม่ถูกแก้หลังการค้นหา และไฟล์ที่เก็บไว้ไม่ได้ถูกเลือกให้ลบ
  ในรอบเดียวกัน · ไม่นับ hard link เป็นสำเนา · ไม่เสนอสำเนาแบบ APFS clone (เช่นที่ได้จาก Duplicate ใน Finder)
  เพราะลบแล้วไม่ได้พื้นที่คืน
- **บนดิสก์อื่น แอประวังกว่าเดิม** — แนะนำเฉพาะไฟล์ build และ dependency ของโปรเจค (ไม่ใช้กฎของโฮมโฟลเดอร์
  กับโฟลเดอร์ชื่อคล้ายกันบนดิสก์นั้น) และ **ไม่ติ๊กเลือกให้ล่วงหน้า** เพราะดิสก์เก็บงานอาจเป็นสำเนาเดียว ·
  ดิสก์ที่จะสแกนต้องเป็นดิสก์ที่ฝั่ง Rust ไล่รายการเอง ไม่รับพาธจากหน้าจอ
- ไม่แนะนำโฟลเดอร์ที่มีตัวโปรแกรมที่กำลังรันอยู่ และข้ามแคชของ Apple (`com.apple.*`)
- เวอร์ชันเบราว์เซอร์ฟังเฉพาะ `127.0.0.1` และทุกคำสั่งต้องมี token สุ่มที่อยู่ในลิงก์
- **ตัวอัปเดตติดตั้งเฉพาะไฟล์ที่ผ่านการตรวจลายเซ็น** — ไฟล์อัปเดตถูกเซ็นด้วยกุญแจของโปรเจคตอน build บน GitHub Actions
  แอปตรวจกับกุญแจสาธารณะที่ฝังอยู่ในแอปก่อนติดตั้ง ไฟล์ที่ถูกแก้แม้ไบต์เดียวจะถูกปฏิเสธ · ไม่ติดตั้งเองโดยไม่ถาม
  และไม่ติดตั้งระหว่างสแกนหรือล้างพื้นที่
- **ผู้ช่วย AI ทำได้แค่ดูและเสนอ** — Claude Code ถูกเปิดโดยปิดเครื่องมือของตัวเองทั้งหมด (`--tools ""`
  ไม่มีสั่งงาน shell อ่าน/เขียนไฟล์ หรือเข้าเว็บ) เห็นเฉพาะเครื่องมือของแอปที่อ่านอย่างเดียว ผ่านเซิร์ฟเวอร์ MCP
  บน `127.0.0.1` ที่เปิดเฉพาะตอนตอบและต้องมี token สุ่ม · อ่านไฟล์ได้เฉพาะชื่อในรายการ (`package.json` `Info.plist` README …)
  ที่อยู่ในพื้นที่ที่สแกน ไม่ตามลิงก์ ไม่เกิน 4 KB · รายการที่เสนอต้องเป็นรายการในคำแนะนำปัจจุบัน
  และการลบยังผ่านขั้นยืนยันเดิมทุกครั้ง

## โครงสร้าง

```
crates/core/      Rust: สแกน, จัดหมวด, กฎคำแนะนำ, การลบ, API แบบ JSON
  src/listing.rs  อ่านทั้งโฟลเดอร์ทีละชุด (macOS: getattrlistbulk, Windows: FileIdBothDirectoryInfo)
  src/scan.rs     เดินโฟลเดอร์แบบขนาน (rayon) → tree.rs
  src/rules.rs    กฎ "ลบได้ปลอดภัย / ดูก่อนลบ" — ตาราง RULES แยก macOS / Windows
  src/exclude.rs  รายการยกเว้นของผู้ใช้ (exclusions.json)
  src/history.rs  ประวัติการล้าง (ไฟล์ .jsonl ครั้งละไฟล์)
  src/sysinfo.rs  ข้อมูลจาก xcrun simctl (runtime) และวันเปิดแอปล่าสุด (macOS)
  src/api.rs      App::call(cmd, args) ใช้ร่วมกันทั้งแอปและเว็บ
  src/ai.rs       ผู้ช่วย AI: หา/เรียก Claude Code (claude -p, stream-json) และเก็บแต่ละรอบการตอบ
  src/ai_tools.rs เครื่องมือที่ AI ใช้ได้ (อ่านอย่างเดียว + เสนอรายการ) ผ่าน MCP บน 127.0.0.1
crates/web/       เซิร์ฟเวอร์ local สำหรับเปิดในเบราว์เซอร์ (tiny_http)
src-tauri/        แอปเดสก์ท็อป (Tauri 2)
  src/updater.rs  ตัวอัปเดตในแอป (ตรวจ latest.json ของ release ล่าสุด · ดาวน์โหลด · ตรวจลายเซ็น · ติดตั้ง)
ui/               หน้าจอ HTML/CSS/JS ชุดเดียว ใช้ทั้งแอปและเว็บ (ไม่มี build step)
scripts/          dev-web.sh, build-windows.sh, release.sh, make_icon.sh (ไอคอนทุกขนาดจาก src-tauri/icon-source.png)
                  test-update.sh (ทดสอบการอัปเดตกับแอปจริงบน Mac), update-manifest.sh (สร้าง latest.json)
```

## พัฒนา

ต้องมี Rust (`brew install rustup && rustup default stable`) และ Node สำหรับ Tauri CLI

```bash
./scripts/dev-web.sh                                   # http://127.0.0.1:7171/#t=dev แก้ ui/ แล้วรีโหลดได้เลย
cargo run --release -p puri_core --example scan        # สแกนจาก Terminal ดูผลเร็ว ๆ
cd src-tauri && npx @tauri-apps/cli@2 dev              # แอปโหมดพัฒนา
./scripts/release.sh                                   # สร้างไฟล์ทั้ง Mac และ Windows ลง dist/release/
```

สร้างเวอร์ชัน Windows จาก Mac ได้ (MinGW): `rustup target add x86_64-pc-windows-gnu` และ `brew install mingw-w64 nsis`

**ออก release:** แก้เลขเวอร์ชันใน `Cargo.toml` และ `src-tauri/tauri.conf.json` แล้ว push tag เช่น `git tag v0.3.0 && git push origin v0.3.0`
GitHub Actions ([`.github/workflows/release.yml`](.github/workflows/release.yml)) จะ build Mac (universal) และ Windows (MSVC
ไม่ต้องมี `WebView2Loader.dll` ข้างตัว exe) แล้วแนบไฟล์ทั้งหมดพร้อม `SHA256SUMS.txt` เข้า Release ของ tag นั้นเอง
tag ที่มีขีด เช่น `v0.3.0-rc1` จะเป็น pre-release ไม่ทับลิงก์ดาวน์โหลดล่าสุด · กด Run workflow เองได้ถ้าอยากแค่ build ลองโดยไม่ออก release
แอป Mac จะเซ็นและ notarize ให้เมื่อตั้ง secrets `APPLE_CERTIFICATE` `APPLE_CERTIFICATE_PASSWORD` `APPLE_SIGNING_IDENTITY`
`APPLE_ID` `APPLE_PASSWORD` `APPLE_TEAM_ID` ไว้ใน repo (ถ้าไม่มีจะ build แบบไม่เซ็น)
`./scripts/release.sh` ยังใช้ build เองในเครื่องได้เหมือนเดิม

**ตัวอัปเดตในแอป:** workflow เดียวกันเซ็นไฟล์อัปเดต (`PuriCleaner-mac.app.tar.gz` และตัวติดตั้ง Windows) ด้วย secret
`TAURI_SIGNING_PRIVATE_KEY` แล้วแนบ `latest.json` เข้า Release — แอปที่ติดตั้งแล้วอ่านจาก
`releases/latest/download/latest.json` (pre-release จึงไม่ถูกเสนอ) · tag จะไม่ผ่านถ้าไม่มี secret นี้ หรือเลขรุ่นใน
`src-tauri/tauri.conf.json` ไม่ตรงกับ tag · ข้อความ "มีอะไรใหม่" ในแอปมาจาก `docs/release-notes/<รุ่น>.md` (บรรทัดละเรื่อง)
· **กุญแจส่วนตัวมีที่เดียว** (`~/.config/puricleaner/updater.key` บนเครื่องผู้ดูแล) ถ้าหายหรือสร้างทับ
แอปที่ติดตั้งไปแล้วจะอัปเดตไม่ได้อีก · ทดสอบ: `./scripts/test-update.sh` (ใช้กุญแจชั่วคราวและ manifest ใน `127.0.0.1`)
· หลังออกรุ่นทุกครั้งรัน `LIVE=1 ./scripts/test-update.sh` — แอปทดสอบรุ่น 0.0.1 ต้องอัปเดตเป็นรุ่นที่เพิ่งเผยแพร่จาก GitHub จริง

แก้ CSS/JS แล้วให้เพิ่มเลข `?v=` ใน `ui/index.html` ด้วย

## Code signing policy

- **macOS:** signed with Developer ID (Phra Anavach Purivaro, team 7ZFZ2CSF6M) and notarized by Apple.
- **In-app updates** (macOS and Windows) are signed with the project's updater key; the app installs only a file
  that verifies against the public key built into it.
- **Windows:** not code-signed yet, so Windows SmartScreen shows a warning the first time
  (choose **More info › Run anyway**). Each download's SHA-256 is listed in `SHA256SUMS.txt` on the release page.

Only builds made by this repository's GitHub Actions workflow from the tagged source are signed,
and every release is approved by hand before it is signed.

Team roles:

| Role | Members |
|---|---|
| Committers and reviewers | [Phra Anavach Purivaro (@purivaro)](https://github.com/purivaro) |
| Approvers | [Phra Anavach Purivaro (@purivaro)](https://github.com/purivaro) |

Changes from outside contributors are reviewed in pull requests before they are merged.

## Privacy

This program will not transfer any information to other networked systems unless specifically requested
by the user or the person installing or operating it.

Puri Cleaner only reads your disk to measure it and deletes only what you select. The browser version
listens on `127.0.0.1` only.

Your exclusion list and the cleaning history (when, which paths, their sizes, whether they went to the Trash
or were deleted, and why any could not be removed) are kept only on your computer, in `~/Library/Application Support/com.purivaro.puricleaner`
on macOS and `%APPDATA%\com.purivaro.puricleaner` on Windows. The history holds the last 200 runs; **Clear history**
in the history window deletes it. If you use the optional AI assistant described below, it can see that a file
or folder it looks at is on your exclusion list; it cannot read the history.

From version 0.7.0 the desktop app checks for a new version when it opens and every six hours while it stays
open. The check downloads one small file (`latest.json`) from this repository's GitHub Releases, and the update
itself when there is one; nothing about your computer or your disk is sent, though GitHub sees the request's IP
address like any download. To turn the automatic check off, click the version number next to the app name and
untick **Check for updates when the app opens**; the app then contacts GitHub only when you press
**Check for updates**.

The optional AI assistant sends data only after you open its panel and agree to the notice there. It runs
the [Claude Code](https://claude.com/claude-code) program already installed and signed in on your computer,
so your questions, and what the assistant asks to look at (folder names and paths, sizes, last-modified
dates, the app's cleanup suggestions, and short descriptive files such as `package.json` or `Info.plist`,
at most 4 KB each), go to Anthropic under your own Claude account and its terms. Puri Cleaner itself
stores no chat and sends nothing anywhere else. The Windows installer may download Microsoft's WebView2 runtime if it is
missing; that download is covered by [Microsoft's privacy statement](https://privacy.microsoft.com/privacystatement).

## License

[MIT](LICENSE)
