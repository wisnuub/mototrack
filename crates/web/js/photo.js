// Scales a picked picture down and drops its metadata (cameras store GPS
// positions in there) before it leaves the phone.
window.MotoPhoto = {
  async shrink(file) {
    const img = await createImageBitmap(file, { imageOrientation: 'from-image' });
    const k = Math.min(1, 1600 / Math.max(img.width, img.height));
    const c = document.createElement('canvas');
    c.width = Math.round(img.width * k);
    c.height = Math.round(img.height * k);
    const g = c.getContext('2d');
    g.fillStyle = '#fff';
    g.fillRect(0, 0, c.width, c.height);
    g.drawImage(img, 0, 0, c.width, c.height);
    img.close();
    const blob = await new Promise((ok) => c.toBlob(ok, 'image/jpeg', 0.82));
    return new Uint8Array(await blob.arrayBuffer());
  },
};
