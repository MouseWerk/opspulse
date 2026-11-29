// Setzt das Theme vor dem ersten Zeichnen. Eigene Datei, weil die CSP keine Inline-Skripte erlaubt.
// Dunkel ist der Standard. „System“ gilt nur, wenn es jemand ausdrücklich gewählt hat.
(function () {
  var t = 'dark';
  try { t = localStorage.getItem('opspulse-theme') || 'dark'; } catch { /* kein Speicher */ }
  if (t === 'system') {
    t = window.matchMedia && window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
  }
  document.documentElement.setAttribute('data-theme', t === 'light' ? 'light' : 'dark');

  // Seitenleiste breit oder als Symbolleiste, siehe src/lib/navpref.ts.
  var n = 'auto';
  try { n = localStorage.getItem('opspulse-nav') || 'auto'; } catch { /* kein Speicher */ }
  if (n !== 'full' && n !== 'rail') {
    n = window.matchMedia && window.matchMedia('(min-width: 80rem)').matches ? 'full' : 'rail';
  }
  document.documentElement.setAttribute('data-nav', n);
})();
