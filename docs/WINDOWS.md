# Kerang di Windows

## Untuk pengguna

Kebutuhan: Windows 10 atau 11 (64-bit), RAM 8 GB disarankan, ruang kosong
sekitar 2,5 GB, dan koneksi internet untuk unduhan pertama.

1. Jalankan `Kerang-0.1.0-windows-x64-setup.exe`. Tidak perlu hak administrator.
2. Kalau muncul "Windows protected your PC", klik **More info**, lalu
   **Run anyway**. Installer belum memiliki tanda tangan digital.
3. Ikuti wizard sampai selesai, lalu buka **Kerang** dari Start Menu atau desktop.
4. Saat pertama dibuka, Kerang mengunduh model (1,8 GB). Progresnya tampil di
   atas area chat. Kalau terputus, buka lagi dan unduhan dilanjutkan.
5. Setelah status siap, ketik permintaan, misalnya:
   `Tampilkan isi folder Documents`.
6. Perintah yang bisa mengubah file meminta persetujuan. Baca perintahnya dulu,
   lalu pilih **Approve** atau **Deny**.

Agent bekerja di folder home Anda (`C:\Users\<nama>`). Untuk memakai folder
project tertentu: klik kanan shortcut Kerang, pilih **Properties**, lalu ubah
**Start in**.

Tombol pintas: `Ctrl+K` (command palette), `Ctrl+Shift+L` (tema),
`Ctrl+Alt+S` (sidebar), `Ctrl+Alt+I` (inspector).

Tab **Terminal** masih tampilan contoh (mock), sama seperti di macOS. Perintah
yang benar-benar dijalankan tampil sebagai kartu di chat.

## Kalau ada masalah

| Gejala | Yang dilakukan |
|---|---|
| "Model failed to start" | Lihat `%APPDATA%\Kerang\logs\llama-server.log`. Tutup aplikasi berat (memori GPU/RAM), lalu buka lagi. |
| Jendela kosong di Windows 10 | Pasang [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/). |
| Unduhan model gagal | Cek internet atau proxy kantor, lalu buka lagi. |
| Jawaban lambat | Wajar di laptop tanpa GPU besar (sekitar 10 token per detik). |
| `llama-server.exe` tertinggal | Terjadi kalau Kerang dimatikan paksa. Akhiri prosesnya di Task Manager. |

Data (model, sesi chat, log) ada di `%APPDATA%\Kerang`. Uninstall lewat
**Settings > Apps**; Anda akan ditanya apakah data ikut dihapus.

## Untuk developer

```powershell
winget install Rustlang.Rustup --override "-y --default-host x86_64-pc-windows-gnu"
winget install BrechtSanders.WinLibs.POSIX.UCRT
winget install ggml.llamacpp
winget install JRSoftware.InnoSetup
```

Buka terminal baru, lalu:

```powershell
cargo run                                                      # mode debug
cargo test                                                     # test
powershell -ExecutionPolicy Bypass -File scripts\make-installer.ps1   # installer di dist\
```

Icon dibuat ulang dengan `python scripts/make-icon.py installer/kerang.ico`
(butuh Pillow).
