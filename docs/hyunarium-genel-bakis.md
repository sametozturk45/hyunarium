# Hyunarium Projesinin Genel Tanımları

Hyunarium bir linux sistem takibi uygulamasıdır. Linux dağıtımının sağlığını, stabilitesini ve rutin kontrollerini güvence altına alırken; kullanıcıya aynı zamanda bir çok kontrol ve erişim kolaylığı sağlar.
Projenin amacı tek bir uygulama ile, distroya yabancı olan kullanıcıların dahi tüm işlemlerini yapabileceği bir ortam sağlamaktır.

## Neler Yapabiliriz

Hyunarium ile yapabileceklerimiz belli başlı olarak v1 için şu şekildedir:

- Sistem tanımı
- - Kullanıcı sistemde hangi donanımlar takılı bunları görebilmeli, donanıma tıkladığında daha detaylı bir panelde o donanıma ait bilgilere erişebilmelidir.
- Sistem Sağlığı
- - Kullanıcı sisteminde ne kadar ram kullanılıyor, ramler kaç mhzde çalışıyor, ram ısıları neler, cpu ne kadar kullanılıyor, cpu ısıları neler, cpu kaç mhz de çalışıyor, gpu kaç derece, yüzde kaç kullanılıyor ve kaç mhzde çalışıyor bunları görebilmeli
- - Kullanıcı ssd nin ne kadar ömrü kaldı, ne kadar okuma ve yazma yapmış, tahmini ne kadar daha yapabilir, ssd ısısı nedir gibi şeyleri görebilmeli
- - Kullanıcı açılış hızını etkileyen uygulamaları, sistem açılış hızını ne kadar etkilediğini vb görebilmeli
- - Kullanıcı sisteminde herhangi bir zararlı yazılım yada zararlı erişim denemesi var mı görebilmeli
- - Kullanıcı yüklü uygulamaları görebilmeli, kaldırabilmeli, uygulama menüsünden de kaldırabilmeli yada uygulama menüsüne kayıt ekleyebilmeli
- - Kullanıcı sistemde gereksiz var olan dosyaları tarayabilmeli, boyutlarını görebilmeli, toplu seçim gibi seçimler ile seçerek silebilmeli
- Uygulama Yöneticisi
- - Kullanıcı grafik arayüzü ile markette listeleme yapabilmeli, market kaynakları ekleyebilmeli, uygulama detaylarını ve galerisini görebilmeli ve kendi uygulamalarını görüp yönetebilmeli
- - Kullanıcı varsayılan kurulum aracını seçebilmeli (pacman, yay, flatpak ...), yükleme önceliklerini değiştirebilmeli yada indireceği kaynağı değiştirebilmeli
- - Kullanıcı sisteminde ne kadar güncelleme var, hangileri uygulama ve hangileri bağımlılık görebilmeli
- - Kullanıcı sistemde bulunan indirme sonrası kalan ama kullanılmayan bağımlılıkları görebilmeli ve silebilmeli
- - Kullanıcı indirme ve kurulum sonrasında kalan indirme kalıntılarını görebilmeli ve temizleyebilmeli
- - Kullanıcı bir uygulamanın ne kadar depolama tükettiğini görebilmeli ve konumunu görebilmeli
- - Kullanıcı indirme hızını sınırlayabilmeli
- Modüller
- - Uygulama modül kurulumunu destekleyebilmeli, bu sayede özelleştirilmiş modüller oluşturarak farklı ihtiyaçlara hizmet edebilmelidir.


## Teknoloji Tanımları

Uygulama Rust ile yazılacak, şuan için windows ve mac desteği istemiyorum.
Sadece tüm distrolar üzerinde çalışabilecek bir uyguluma yapmamız gerekiyor.
Mümkün olduğunca rust native kalmalı, aksi bir ihtiyaçta kullanıcıya danışılmalıdır.