# Hyunarium Mimarisi

Ürünün amacı: `docs/hyunarium-genel-bakis.md`. Yapılanlar ve kalanlar: `docs/gorevler.md`.

## Paketler

| Klasör | Paket | Görevi |
|---|---|---|
| `src/system` | `hyunarium-system` | Linux ile konuşan her şey. Arayüzü bilmez. |
| `src/app` | `hyunarium` | iced 0.14 arayüzü. Dosya okumaz, komut çalıştırmaz; `hyunarium-system` çağırır. |
| `tests` | `hyunarium-tests` | Bütün testler. Kaynak kodun içinde test yoktur. |

Bağımlılık tek yönlüdür: `app → system`.

### `src/system`

- `packages/`: paket yöneticileri (pacman, dpkg/apt, rpm, flatpak). Yeni bir dağıtım ailesi, ortak arayüzü uygulayan yeni bir dosya demektir.
- `applications`: paketleri ve menü kayıtlarını tek uygulama listesinde birleştirir.
- `shortcuts`, `autostart`, `desktop_entry`: menü kısayolları ve oturum açılışı (XDG).
- `leftovers`: bir uygulamanın ev klasöründeki dosyaları ve sahipsiz kalmış klasörler.
- `cleanup`: önbellek, çöp, günlük, sahipsiz bağımlılık taraması ve temizliği.
- `trash`: çöpe taşıma ve silme. **Bütün silmeler buradan geçer**; korunan klasörleri `ensure_deletable` reddeder.
- `steam`: Steam kütüphaneleri, oyunlar ve Steam'e elle eklenen programlar.
- `wine`: Wine kurulumları (prefix) ve Wine / Proton sürümleri; bulma, ölçme, çöpe taşıma.
- `programs`: işlemleri uygulamalara göre ağaç halinde gruplar, ad ve simge bulur.
- `monitor/`, `processes/`, `storage`, `hardware`, `services`: ölçümler, görevler, diskler, donanım, systemd.
- `updates`, `snapshots`: güncelleme denetimi ve kurulumu, snapper noktaları.
- `store`, `download`: Flathub ve dağıtım katalogları, simgeler, ekran görüntüleri; paket ve AUR araması.
- `space`: klasör boyutu ağacı. `problems`: günlük ve çökme kayıtları. `network`: trafik, kapılar, güvenlik duvarı.
- `containers`: Docker ve Podman. `power`: güç profilleri. `wine_tools`: yedek, kopya, betikteki sürüm.
- `backup/`: tek dosyalık sistem yedeği. `content` neyin gireceğini seçer, `restore` geri yükler.
- `settings`, `alerts`: ayarlar ve neyin ne zaman uyarı olacağı.
- `command`: dış komut çalıştırmanın tek yeri.

`cargo run -p hyunarium-system --example inspect` bütün okuma işlemlerini terminale yazar, hiçbir şeyi değiştirmez.

### `src/app`

- `application.rs`: pencere, sol menü, bildirimler, ölçüm döngüsü. `pages/`: her sayfa kendi durumunu ve mesajlarını tutar.
- `background.rs`: kullanıcı istemeden dönen işler: ölçüm, sağlık denetimi, tepsi simgesi, tek pencere soketi.
- `format.rs`: kullanıcıya görünen birim, tarih ve hata metinleri. `theme.rs`: renkler ve ölçüler.
- Yavaş işler arka planda çalışır (`pages::in_background`), arayüzü bekletmez.

## Kararlar

1. **Arayüz root olarak çalışmaz, root servisi de yoktur.** Yetki isteyen işlem `pkexec` ile, o an sorulan şifreyle yapılır. Toplu işlem tek şifre ister.
2. **Komutlara kullanıcı girdisi kabuk metni olarak verilmez.** Paket ve servis adları doğrulanır, argümanlar tırnaklanır.
3. **Disk sağlığı udisks2'den, RAM modülleri udev'den okunur**; ikisi de root istemez.
4. **Ayar ve veri klasörleri çöpe taşınır.** Kalıcı silinen tek şey önbellek türü, yeniden oluşan dosyalardır.
5. **Artık eşleştirmesi temkinlidir.** Genel adlar (`studio`, `data`…) ve başka bir uygulamaya ait klasörler eşleşmez. Emin olunmayanlar seçili gelmez.
6. **Sistem menü kayıtları değiştirilmez.** Gizleme, kullanıcı klasörüne `X-Hyunarium-Override=true` işaretli bir kopya yazar; geri alınca bu kopya silinir.
7. **iced kenar yumuşatması kapalı**: açıkken bir sayfadaki grafiklerden yalnız sonuncusu çiziliyor. Çizgiler `widgets/chart.rs` içinde yumuşatılır.
8. **Yazı tipi gömülüdür** (`HyunariumSans`, Adwaita Sans'tan üretildi, OFL): her dağıtımda aynı görünür. iced değişken yazı tipinin kalın halini seçemediği için üç ayrı dosya var.
9. **İşlem adı değil program adı gösterilir.** Sıra: Steam numarası, Wine kurulumu, systemd birimi, kurulum klasörü, dosya adı. Klasör dosya adından önce gelir; yoksa Brave Origin, Brave sanılır.
10. **Bir Wine kurulumunun kullandığı sürüm `config_info` içindeki yoldan bulunur**; sürüm numarası bütün Valve sürümlerinde aynı olabiliyor.
11. **Çalışan bir programın kullandığı Wine kurulumu silinmez.** Steam'in kendi Proton'ları ve oyunları yalnız Steam üzerinden kaldırılır.
12. **Uzun kurulumların çıktısı boruya değil bellekteki bir dosyaya yazılır**; Hyunarium kapanırsa paket yöneticisi yarıda kalmaz.
13. **AUR yalnız terminalde kurulur ve güncellenir**: kullanıcı kurulum dosyasını görüp sorulara kendi yanıt verir.
14. **Sistem paketleri tek tek güncellenmez**; Arch bunu desteklemez.
15. **Baştan beri duran servis bildirim üretmez**, yalnız menüde sayı olarak görünür; sonradan duranlar bildirilir.
16. **Yedek bir `tar.zst` dosyasıdır**; başında `hyunarium.json` açıklaması durur. Önbellekler girmez; tarayıcı tabanlı programların ayarları ve oturum verileri ayrılır.
17. **Yedekteki yollara ve adlara güvenilmez**: ev klasörü dışına çıkan yol, listede olmayan `/etc` dosyası ve geçersiz paket adı atılır. `fstab`, kullanıcılar ve açılış ayarları hiç yedeklenmez, başka bilgisayarı açılmaz hale getirir.
18. **Geri yükleme üzerine yazmaz, birleştirir.** Değişen dosyaların eski hali `~/Hyunarium Yedekleri/Geri yükleme öncesi` ve `/var/lib/hyunarium` içinde kalır.

## Kurallar

- Kod ve tanımlayıcılar İngilizce, kısaltmasız. Arayüz metinleri Türkçe.
- Yeni silme veya yazma davranışı testsiz eklenmez; testler geçici ev klasöründe çalışır.

## Geliştirme

```sh
cargo test -p hyunarium-tests
cargo clippy --workspace --all-targets
scripts/install-local.sh              # derle, kullanıcıya kur ya da güncelle
scripts/install-local.sh --uninstall
```

`HYUNARIUM_PAGE` (`overview`, `performance`, `processes`, `sensors`, `applications`, `wine`, `cleanup`, `startup`, `computer`, `problems`, `store`, `updates`, `space`, `containers`, `backup`, `network`, `settings`) açılış sayfasını, `HYUNARIUM_THEME` (`light`, `dark`) temayı seçer.

Gizli ekranda (Xvfb) denerken ekran kartı kullanılmaz: `ICED_BACKEND=tiny-skia VK_DRIVER_FILES=/dev/null LIBGL_ALWAYS_SOFTWARE=1`. Aynı anda birçok pencereyi ekran kartıyla açmak masaüstünü çökertebilir.
