// Run from any directory after updating the reviewed client name catalog.
import { readFileSync, writeFileSync } from 'node:fs';
const source=new URL('../../rust/assets/game-names.json',import.meta.url);
const {entries}=JSON.parse(readFileSync(source,'utf8'));
// Keep display-only names separate. In particular, do not turn a translated
// title without a store ID into a new identity or an automatic association.
const {entries:labels}=JSON.parse(readFileSync(new URL('../../rust/assets/game-labels.json',import.meta.url),'utf8'));
writeFileSync(new URL('./game-directory.json',import.meta.url),JSON.stringify({entries,labels})+'\n','utf8');
console.log(`Prepared ${entries.length} reviewed game identities and ${labels.length} display labels.`);
