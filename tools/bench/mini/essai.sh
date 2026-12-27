# Mini-extension « messages » dans TitanFox : <TitanFox.app>
app="$(cd "$1" && pwd)"; ici="$(cd "$(dirname "$0")" && pwd)"; p="$(mktemp -d)"; port=8137; id=aaaabbbbccccddddeeeeffffgggghhhh
mkdir -p "$p/extensions/$id"; cp "$ici"/ext/* "$p/extensions/$id/"
echo "{\"webview_extensions\": true, \"mcp_enabled\": true, \"mcp_port\": $port, \"mcp_notice\": false, \"check_updates\": false, \"addons_auto_update\": false, \"background_prompt_done\": true, \"edge_prompt_done\": true, \"restore_session\": false}" > "$p/settings.json"
mkdir "$p/site"; echo '<title>x</title>page' > "$p/site/index.html"; (cd "$p/site" && exec python3 -m http.server 8198 --bind 127.0.0.1) > /dev/null 2>&1 &
sw_vers -productVersion
for i in $(seq 40); do curl -sf -o /dev/null http://127.0.0.1:8198/ && break; sleep 0.5; done
open -n -a "$app" --stdout mini.log --stderr mini.log --env "TITANFOX_PROFILE_DIR=$p"; sleep 12; open -a "$app" http://127.0.0.1:8198/; sleep 14
curl -s -m 10 "http://127.0.0.1:$port/mcp" -H "Authorization: Bearer $(cat "$p/mcp-token")" -H "Content-Type: application/json" -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"eval_js","arguments":{"script":"document.documentElement.dataset.essai"}}}' | python3 -c 'import json,sys; t=json.load(sys.stdin)["result"]["content"][0]["text"]; print(json.dumps(json.loads(json.loads(t)), indent=1, ensure_ascii=False))'
grep -i "extension" mini.log | tail -4
