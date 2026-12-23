// React'in zamanlayıcısı tek bir MessageChannel'a bağlıdır. WebKit'te kanal iletileri ağ
// sürecinden geçer; o süreç yeniden başlayınca (uzun süre arkada kalan pencerede olur) eski
// kanal sessizce ölür ve arayüz yalnızca tıklanınca yenilenir. React `setImmediate` varsa onu
// kullanır: burada ileti gelmezse kanalı yeniden açan bir sürümü verilir.
// Modüllerden önce çalışsın diye bütün giriş sayfalarında klasik betik olarak yüklenir.
(function () {
  if (typeof setImmediate === "function" || typeof MessageChannel !== "function") return;
  var LOST_MS = 100;
  var jobs = [];
  var channel = null;
  var waiting = false;
  var timer = 0;

  function open() {
    if (channel) {
      channel.port1.onmessage = null;
      channel.port1.close();
    }
    channel = new MessageChannel();
    channel.port1.onmessage = run;
  }

  function run() {
    if (!waiting) return;
    waiting = false;
    clearTimeout(timer);
    var batch = jobs;
    jobs = [];
    for (var i = 0; i < batch.length; i++) {
      try {
        batch[i]();
      } catch (e) {
        reportError(e);
      }
    }
  }

  function lost() {
    if (!waiting) return;
    open();
    run();
  }

  open();
  globalThis.setImmediate = function (job) {
    jobs.push(job);
    if (waiting) return;
    waiting = true;
    timer = setTimeout(lost, LOST_MS);
    channel.port2.postMessage(null);
  };
})();
