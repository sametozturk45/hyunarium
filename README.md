<p align="center">
  <img src="src/app/resources/hyunarium.svg" width="96" alt="Hyunarium simgesi">
</p>

<h1 align="center">Hyunarium</h1>

<p align="center">Linux bilgisayarını tek bir uygulamadan yönet.</p>

Hyunarium; görev yöneticisini, uygulama kaldırıcıyı, temizlik aracını, marketi, güncellemeleri ve yedeklemeyi tek pencerede toplar. Amacı, kullandığı dağıtıma yabancı olan birinin bile işlerini terminal açmadan halledebilmesidir. Rust ve [iced](https://iced.rs) ile yazılmıştır, arayüzü Türkçedir.

> [!WARNING]
> Proje geliştirme aşamasında (0.2.0). Günlük olarak yalnızca CachyOS (Arch tabanlı) üzerinde kullanılıyor ve bazı işlemler henüz gerçek sistemde uçtan uca denenmedi. Ayrıntılar [Durum](#durum) bölümünde.

## Neler yapabilir?

### İzleme

- **Genel Bakış ve Performans:** işlemci, bellek, ekran kartı, disk ve ağ grafikleri
- **Görev Yöneticisi:** işlemleri uygulama adı ve simgesiyle, açılıp kapanan bir ağaçta gösterir
- **Sıcaklık ve Fanlar:** bütün sensörler, en düşük ve en yüksek değerleriyle (fan hızı yalnızca gösterilir)
- **Bilgisayarım:** donanım bilgileri, RAM modülleri ve disk ömrü
- **Sorunlar:** çalışmayan servisler, çöken programlar, sistem hataları ve reddedilen girişler
- **Uyarılar:** ısınma, dolan disk veya ekran kartı belleği, duran servis ve çöken programlar için bildirim

### Uygulamalar

- **Uygulamalar:** tekli veya çoklu kaldırma, artık dosyaları bulma, menü kısayolu oluşturma, düzenleme ve gizleme
- **Market:** dağıtım deposu, Flathub ve AUR araması
- **Güncellemeler:** sistem, Flatpak ve AUR güncellemeleri; snapper varsa öncesinde geri dönüş noktası
- **Wine ve Proton:** kurulumlar, boyutları ve kullandıkları sürüm; yedekleme, kopyalama ve başlatma
- **Docker ve Podman:** kapsayıcılar, imajlar, veri birimleri ve derleme önbelleği

### Bakım

- **Temizlik:** önbellekler, çöp, günlükler, sahipsiz bağımlılıklar ve silinmiş uygulamalardan kalan klasörler
- **Disk Analizi:** yer kaplayan klasörler ve en büyük dosyalar
- **Başlangıç ve Servisler:** açılış süresi, oturumla başlayan programlar ve systemd servisleri
- **Ağ ve Güvenlik:** uygulama başına internet kullanımı (TCP), açık kapılar ve güvenlik duvarı
- **Yedekleme:** ayarları, temaları ve uygulama listesini tek dosyada saklar, seçerek geri yükler

## Kurulum

Gerekenler: Linux, [Rust](https://rustup.rs) 1.88 veya üstü ve bir C derleyicisi (bağlayıcı için).

```sh
git clone https://github.com/sametozturk45/hyunarium.git
cd hyunarium
scripts/install-local.sh
```

Betik uygulamayı derler, `~/.local/bin/hyunarium` konumuna kurar ve uygulama menüsüne ekler. Yönetici yetkisi istemez. Güncellemek için `git pull` sonrasında aynı betiği yeniden çalıştır.

Kaldırmak için:

```sh
scripts/install-local.sh --uninstall
```

Paket yöneticisi, snapper, Docker veya Wine gibi araçlara bağlı özellikler, ilgili araç sistemde kuruluysa çalışır.

## Güvenlik yaklaşımı

- Kişisel ve sistem açısından önemli klasörler silinmeye karşı korunur.
- Yönetici yetkisi yalnızca gereken işlemde, sistemin kendi şifre penceresiyle istenir.
- AUR paketleri yalnızca terminalde kurulur; böylece kurulum dosyasını inceleyebilirsin.
- Yedekten dönerken değişen dosyaların eski hali saklanır.
- **Yedekler şifrelenmez.** Oturumları veya anahtarları yedeğe eklersen dosyayı güvenli bir yerde tut.

## Durum

| Ortam | Durum |
|---|---|
| Arch tabanlı (pacman) | CachyOS üzerinde geliştiriliyor ve kullanılıyor |
| Debian / Ubuntu, Fedora, openSUSE | Paket yöneticisi desteği yazıldı, gerçek sistemde denenmedi |
| AMD ekran kartı | Kullanılıyor |
| NVIDIA, Intel ekran kartı | Gerçek donanımda denenmedi; NVIDIA'da işlem başına kullanım gösterilmez |

Sistem güncelleme, marketten kurma, geri dönüş noktaları ve güvenlik duvarı gibi yönetici yetkisi isteyen işlemlerin kodu hazır, ancak uçtan uca denenmeleri sürüyor. Güncel liste ve planlananlar: [docs/gorevler.md](docs/gorevler.md).

## Geliştirme

| Klasör | Görevi |
|---|---|
| `src/system` | Linux ile konuşan her şey; arayüzü bilmez |
| `src/app` | iced arayüzü |
| `tests` | Bütün testler |

```sh
cargo run -p hyunarium                             # uygulamayı çalıştır
cargo test -p hyunarium-tests                      # testler
cargo clippy --workspace --all-targets             # denetim
cargo run -p hyunarium-system --example inspect    # okunan bilgileri terminale yaz, hiçbir şeyi değiştirmez
```

Tasarım kararları ve kurallar: [docs/mimari.md](docs/mimari.md).
