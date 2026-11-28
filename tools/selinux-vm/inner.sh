# Läuft in der VM; die Ausgabe geht auf die serielle Konsole und wird dort ausgewertet.
# Läuft in der VM (Rocky 9, SELinux enforcing): Agent holen, abfragen, Ergebnis auf die Konsole.
set -x
exec < /dev/null
cd /root
for f in opspulse-agent agent.toml client.py; do curl -fsS -o $f http://10.0.2.2:8000/$f; done
chmod +x opspulse-agent
echo "=== GROUND TRUTH"; getenforce; sestatus | head -6; rpm -q container-selinux || true
echo "AVC-Denials letzte 24h laut ausearch: $(ausearch -m avc -ts today 2>/dev/null | grep -c 'type=AVC')"
echo "=== AGENT"
./opspulse-agent --config agent.toml >/tmp/agent.log 2>&1 &
sleep 2
python3 client.py selinux_status host_info list_units 2>&1 | cut -c1-700
echo "=== HASH (sshd_config mit SELinux-Kontext)"
python3 - <<'PY'
import socket,struct,json
s=socket.socket(socket.AF_UNIX); s.connect("/tmp/a.sock")
b=json.dumps({"id":9,"protocol_version":1,"request":{"method":"hash_files","params":{"paths":["/etc/ssh/sshd_config"]}}}).encode()
s.sendall(struct.pack(">I",len(b))+b); h=b""
while len(h)<4: h+=s.recv(4-len(h))
n=struct.unpack(">I",h)[0]; d=b""
while len(d)<n: d+=s.recv(n-len(d))
print(json.dumps(json.loads(d)["outcome"])[:400])
PY
ls -Z /etc/ssh/sshd_config
echo "=== DONE"
sync; sleep 2; poweroff
