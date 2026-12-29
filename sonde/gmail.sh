set -u; app="$(cd "$1" && pwd)"; out="$2"; mkdir -p "$out"; p="$(mktemp -d)"; port=8135
echo '{"mcp_enabled": true, "mcp_port": 8135, "mcp_notice": false, "check_updates": false, "addons_auto_update": false, "background_prompt_done": true, "restore_session": false, "edge_dock_asked": true, "edge_prompt_done": true}' > "$p/settings.json"
call() { curl -s -m 12 "http://127.0.0.1:$port/mcp" -H "Authorization: Bearer $(cat "$p/mcp-token")" -H "Content-Type: application/json" -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["result"]["content"][0]["text"][:600])' 2>/dev/null || echo "SANS REPONSE"; }
js() { call eval_js "$(python3 -c 'import json,sys; print(json.dumps({"script": sys.argv[1]}))' "$1")"; }
clic() { js "(()=>{const w=$1;const t=document.createTreeWalker(document.body,4);const hits=[];while(t.nextNode()){const v=t.currentNode.nodeValue.trim();if(w.some(x=>v.startsWith(x))){const e=t.currentNode.parentElement.closest('a,button,[role=menuitem],[role=button],li')||t.currentNode.parentElement;if(e.getClientRects().length)hits.push(e)}}const e=hits[0];if(!e)return 'rien';e.click();return e.tagName+' '+(e.href||'')+' '+(e.target||'')+' sur '+hits.length})()"; }
etat() { echo "-- $1"; call list_tabs '{}'; js "location.href.slice(0,140)+' | '+document.title+' | '+(document.body?document.body.innerText.slice(0,160).replace(/\\n/g,' / '):'')"; screencapture -x "$out/$1.png"; ps -Ao pid,pcpu,rss,comm | grep -E "WebContent|titanfox" | grep -v grep | sed 's/com.apple.*XPC.*MacOS.//' | head -5; }
cherche() { pgrep -x titanfox > /dev/null || echo "TITANFOX ARRETE"; ls ~/Library/Logs/DiagnosticReports/ 2>/dev/null; }
open -n -a "$app" --stdout "$out/l.log" --stderr "$out/l.log" --env "TITANFOX_PROFILE_DIR=$p" --args "$DEPART"; sleep 15
etat 1-depart; clic '["Créer un compte","Create account","Create an account"]'; sleep 6
etat 2-creer; clic '["Pour mon usage personnel","For my personal use","For personal use"]'; sleep 9
etat 3-perso; cherche
js "(()=>{const s=(n,v)=>{const e=document.querySelector('input[name='+n+']');if(!e)return n+' absent';e.focus();Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,v);e.dispatchEvent(new Event('input',{bubbles:true}));return n};return s('firstName','Renard')})()"
clic '["Suivant","Next"]'; sleep 9; etat 4-suivant; sleep 12; etat 5-attente; cherche
for f in ~/Library/Logs/DiagnosticReports/*{WebContent,titanfox}*; do [ -f "$f" ] && cp "$f" "$out/"; done
cat "$out/l.log" | tail -25; cat "$p/logs/page-figee.txt" 2>/dev/null | head -60
