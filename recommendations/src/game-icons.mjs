import { createHash } from 'node:crypto';
import { need } from './contracts.mjs';

// A fixed 64x64 RGBA thumbnail, never a URL or an executable/image file.
// No codec on the public write path, no EXIF, filenames, paths or hidden RGB.
const size=64*64*4;
const sha=/^[0-9a-f]{64}$/;
function thumbnail(value) {
  need(typeof value==='string' && value.length===4*Math.ceil(size/3),'invalid_game_icon');
  const pixels=Buffer.from(value,'base64');
  need(pixels.length===size && pixels.toString('base64')===value,'invalid_game_icon');
  let visible=0;
  for(let i=0;i<size;i+=4) {
    if(pixels[i+3]===0) pixels.fill(0,i,i+3);
    else if(pixels[i+3]>=32) visible++;
  }
  need(visible>=64,'invalid_game_icon');
  return {pixels,hash:createHash('sha256').update(pixels).digest('hex')};
}
export function gameIcons(db) {
  const save=db.prepare('INSERT INTO recipe_icons(recipe,hash,pixels) VALUES (?,?,?) ON CONFLICT(recipe) DO UPDATE SET hash=excluded.hash,pixels=excluded.pixels');
  const remove=db.prepare('DELETE FROM recipe_icons WHERE recipe=?');
  const present=db.prepare('SELECT 1 FROM recipe_icons WHERE recipe=?');
  const find=db.prepare("SELECT i.pixels FROM recipe_icons i JOIN recipes r ON r.id=i.recipe JOIN users u ON r.author=u.id WHERE i.hash=? AND r.status='visible' AND u.blocked=0 LIMIT 1");
  return {
    has(id) { return Boolean(present.get(id)); },
    save(id,value) {
      // Old clients leave existing images untouched. Only an explicit null clears one.
      if(value===undefined) return;
      if(value===null) { remove.run(id); return; }
      const {hash,pixels}=thumbnail(value);
      save.run(id,hash,pixels);
    },
    read(query) {
      need(query && query.length<=12*65-1,'invalid_game_icon');
      const keys=query.split(',');
      need(keys.length<=12 && keys.every(k=>sha.test(k)) && new Set(keys).size===keys.length,'invalid_game_icon');
      const icons={};
      for(const key of keys) {
        const match=find.get(key);
        if(match) icons[key]=Buffer.from(match.pixels).toString('base64');
      }
      return {icons};
    }
  };
}

// A user publishing several recipes has one vote per image. A newer single
// upload must not replace an established icon for a whole cross-store group.
export function chooseIcon(icons) {
  let best;
  for(const candidate of icons.values()) {
    if(!best || candidate.authors.size>best.authors.size ||
       (candidate.authors.size===best.authors.size && (candidate.first<best.first ||
       (candidate.first===best.first && candidate.hash<best.hash)))) best=candidate;
  }
  return best?.hash;
}
