Quest Rust — Portable (egui)

1. แตก ZIP ทั้งโฟลเดอร์
2. ติดตั้งและเปิด MuMu 12
3. เปิด START.vbs หรือ QuestRust.exe เลือกจอ MuMu และงานที่ต้องการ
4. CROP.bat เปิด CropTemplate และ SETUP.bat ตรวจไฟล์ที่จำเป็น

มี config.json, templates, runtime และซอร์สพร้อม OpenCV SDK
ไม่ต้องติดตั้ง Python หรือ Rust เพื่อรัน ตัวคอมไพล์ Rust/Cargo จำเป็นเฉพาะเมื่อ build ใหม่
ไม่บรรจุ target, EXE รุ่นเก่า และ shots ที่ใช้ดีบัคในเครื่องเดิม

อัปเดตผ่านปุ่ม "อัปเดต" จาก repository quest-rust-releases
หยุดงานทุกจอก่อนติดตั้งเวอร์ชันใหม่ โปรแกรมเปิดใหม่อัตโนมัติ

AUTO จาก RAM (Windows x64)
บอทใช้ runtime\pwsh-7.4.22\pwsh.exe ที่มากับ ZIP ก่อน PowerShell ใน PATH เพื่อแก้ CET และ pipe 232
ไม่ต้องติดตั้ง PowerShell เพิ่ม ให้เก็บโฟลเดอร์ runtime ไว้ครบชุด
PowerShell 7.4.22 (Microsoft) https://github.com/PowerShell/PowerShell/releases/tag/v7.4.22
SHA-256 (PowerShell-7.4.22-win-x64.zip): 5f89f51860a1a3b07937945663afd7cbd44387361ff9985f5758939cb9bd6359
License and third-party notices: runtime/pwsh-7.4.22/LICENSE.txt and ThirdPartyNotices.txt
