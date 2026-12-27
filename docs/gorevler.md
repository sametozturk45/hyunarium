# Hyunarium Görev Listesi

Her oturum buradan devam eder. `[x]` bitti, `[~]` sürüyor, `[ ]` bekliyor.
**KARAR** yazan madde kullanıcıya sorulmadan yapılmaz. Mimari: `docs/mimari.md`.

Proje 2026-12-26'da sıfırdan yazıldı (0.2.0). Eski sürüm yerel `yedek/ilk-surum` dalında.

## Yapılanlar

- [x] Genel Bakış: işlemci, bellek, ekran kartı, ağ, disk grafikleri; en çok kullananlar; sıcaklıklar
- [x] Performans: işlemci, bellek, her ekran kartı, disk ve ağ için ayrı büyük grafik ve ayrıntılar
- [x] Görev Yöneticisi: uygulama adı ve simgesiyle açılıp kapanan ağaç, işlem başına ekran kartı kullanımı, kapatma
- [x] Sıcaklık ve Fanlar: bütün sensörler, en düşük / en yüksek değer
- [x] Uygulamalar: liste, kaldırma, artık dosyalar, menüden gizleme, kısayol oluşturma ve düzenleme; çoklu seçimle kaldırma ve gizleme; Steam oyunları
- [x] Wine ve Proton: kurulumlar, oyunları ve boyutları, kullanan sürümler; başlatma, menüye ekleme, çöpe taşıma
- [x] Temizlik: önbellekler, çöp, günlükler, sahipsiz bağımlılıklar, silinmiş uygulamaların ve Steam oyunlarının klasörleri
- [x] Başlangıç ve Servisler: açılış süresi, oturumla başlayanlar, systemd servisleri
- [x] Bilgisayarım: donanım, RAM modülleri ve hızları, disk ömrü
- [x] Güncellemeler: sistem, Flatpak ve AUR; uygulamalar ve sistem parçaları ayrı, boyutlar, canlı çıktı, bekleyen ayar dosyaları
- [x] Geri dönüş noktaları (snapper): listeleme, oluşturma, silme, güncellemeden önce kendiliğinden alma
- [x] Market: depo, Flathub ve AUR araması, kategoriler, ayrıntı ve ekran görüntüleri, kurma
- [x] Disk Analizi: klasörler, en büyük dosyalar, çöpe taşıma
- [x] Sorunlar: çalışmayan servisler, çöken programlar, sistem hataları, reddedilen girişler
- [x] Ağ ve Güvenlik: uygulama başına internet (TCP), açık kapılar, güvenlik duvarı
- [x] Docker / Podman: kapsayıcılar, imajlar, veri birimleri, derleme önbelleği
- [x] Wine araçları: yedekleme, geri yükleme, kopyalama, betikteki Proton sürümünü değiştirme, birlikte başlatma
- [x] Yedekleme: ayarlar, temalar, uygulama listesi, sistem ayarları; isteğe bağlı oturumlar ve anahtarlar; harici diske alma, seçerek geri yükleme
- [x] Uyarılar: ısınma, dolan ekran kartı belleği (en çok kullananlarla), dolan ve yıpranan disk, duran servis, çöken program
- [x] Güç profili, tepsi simgesi, tema ve uyarı ayarları, tek pencere
- [x] Kullanıcıya kurulum betiği

## Gerçek sistemde denenecekler

Kodu yazıldı, parçaları testli, ama uçtan uca gerçek sistemde çalıştırılmadı.

- [ ] Sistem ve Flatpak güncellemesi, marketten kurma, AUR'un terminalde açılması
- [ ] Yedekten sistem ayarlarını ve eksik uygulamaları geri yükleme (şifre ister; komutlar yalıtılmış `/etc` kopyasında denendi)
- [ ] Geri dönüş noktası listeleme, oluşturma, silme (hepsi şifre ister)
- [ ] Güvenlik duvarını açıp kapatma ve kuralları gösterme
- [ ] Docker'da başlatma, durdurma, silme, önbellek temizleme
- [ ] Uygulama kaldırma (tek ve çoklu) ve şifre penceresi
- [ ] Bottles ve Heroic kurulumları (bu bilgisayarda yok, yalnız klasör biçimiyle tanınıyor)
- [ ] Temizlik sayfasından gerçek silme
- [ ] Servis açma / kapatma / yeniden başlatma
- [ ] Anakart fanları için `it87` sürücüsünü yükleme düğmesi
- [ ] Fedora ve openSUSE (dnf / zypper çıktıları yalnız örnek metinlerle test edildi)
- [ ] NVIDIA ve Intel ekran kartı (NVIDIA'da işlem başına kullanım gösterilmez)

## Kalanlar

- [ ] **KARAR** Fan hızını ayarlama (kullanıcı 2026-12-26'da şimdilik istemedi; şu an yalnız gösteriliyor, yanlış ayar donanımı ısıtabilir)
- [ ] Market: yeni kaynak (depo) ekleme
- [ ] Güncellemelerden hangilerinin güvenlik açığı kapattığını gösterme (Arch'ta `arch-audit` gerekir)
- [ ] Varsayılan kurulum aracı ve öncelik seçimi, indirme hızı sınırı
- [ ] **KARAR** Güvenlik: zararlı yazılım ve erişim denemesi kontrolü (hangi araçla)
- [ ] RAM sıcaklığı (`spd5118` sürücüsü yüklüyse Sensörler'de kendiliğinden görünür)
- [ ] Yedekleme: kendiliğinden düzenli yedek, parola ile şifreleme
- [ ] Arayüzde dil seçimi (şu an yalnız Türkçe)
- [ ] Modül sistemi: kullanıcı açıkça söyleyene kadar yazılmayacak (`docs/modüller`)
