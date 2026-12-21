#!/usr/bin/env bash
# Fills the running development server with a family to look at: a household
# with a member in every role, a pin board with notes from several of them,
# and a home with its plan, recurring jobs, meters and manual. It goes the app's own way throughout: each person signs in through
# Dex, joins by invitation and writes through the sync endpoint.
#
# Safe to run again: who is a member stays one, and the notes keep their ids.
#
# Needs LAFAMILIA_PUBLIC_URL (as in local.env), curl, jq and openssl. Ada
# must administer the server (open the setup link that `make dev` prints).
set -euo pipefail

server="${LAFAMILIA_PUBLIC_URL:?set LAFAMILIA_PUBLIC_URL}"
client="lafamilia-android"
redirect="io.generalpawz.lafamilia.dev:/oauth"
household_name="Familie Lovelace"

b64url() { openssl base64 -A | tr '+/' '-_' | tr -d '='; }
fail() { echo "$1" >&2; exit 1; }

# Signs a test person in as the app does and prints their access token.
sign_in() {
  local jar verifier challenge state url next origin code post=0
  jar="$(mktemp)"
  verifier="$(openssl rand 32 | b64url)"
  challenge="$(printf '%s' "$verifier" | openssl dgst -sha256 -binary | b64url)"
  state="$(openssl rand 16 | b64url)"
  url="$server/v1/auth/app/authorize?response_type=code&client_id=$client&redirect_uri=$redirect&state=$state&code_challenge=$challenge&code_challenge_method=S256"
  for _ in $(seq 1 14); do
    if [ "$post" = 1 ]; then
      next="$(curl -sS -o /dev/null -D - -b "$jar" -c "$jar" --data-urlencode "login=$1" --data-urlencode "password=password" "$url")"
      post=0
    else
      next="$(curl -sS -o /dev/null -D - -b "$jar" -c "$jar" "$url")"
    fi
    next="$(printf '%s' "$next" | tr -d '\r' | sed -n 's/^[Ll]ocation: //p' | tail -n 1)"
    if [ -z "$next" ]; then
      case "$url" in */dex/auth/local/login*) post=1; continue ;; *) break ;; esac
    fi
    origin="$(printf '%s' "$url" | sed -E 's|^(https?://[^/]+).*|\1|')"
    case "$next" in /*) url="$origin$next" ;; *) url="$next" ;; esac
    case "$url" in http://* | https://*) ;; *) break ;; esac
  done
  rm -f "$jar"
  code="$(printf '%s' "$url" | sed -n 's/.*[?&]code=\([^&]*\).*/\1/p')"
  [ -n "$code" ] || fail "$1 could not sign in (ended at ${url%%\?*})"
  curl -sS "$server/v1/auth/app/token" -d grant_type=authorization_code -d "client_id=$client" \
    -d "code=$code" --data-urlencode "redirect_uri=$redirect" -d "code_verifier=$verifier" | jq -er .access_token
}

# api TOKEN METHOD PATH [JSON]
api() {
  curl -sS --fail-with-body -X "$2" -H "Authorization: Bearer $1" ${4:+-H "Content-Type: application/json" -d "$4"} "$server$3"
}

ada="$(sign_in ada@example.org)"
household="$(api "$ada" GET /v1/households | jq -c '.households[0] // empty')"
if [ -z "$household" ]; then
  household="$(api "$ada" POST /v1/households "$(jq -nc --arg name "$household_name" '{name: $name}')")" ||
    fail "Ada could not found a household: does she administer the server? $household"
  echo "founded $household_name"
fi
id="$(printf '%s' "$household" | jq -r .id)"
space="$(printf '%s' "$household" | jq -r '.spaces[] | select(.kind == "household") | .id')"

declare -A token=([ada]="$ada")
for entry in grace:adult alan:teen katherine:child emmy:guest; do
  who="${entry%%:*}" role="${entry##*:}"
  token[$who]="$(sign_in "$who@example.org")"
  if api "${token[$who]}" GET /v1/households | jq -e --arg id "$id" 'any(.households[]; .id == $id)' >/dev/null; then
    continue
  fi
  code="$(api "$ada" POST "/v1/households/$id/invitations" "{\"role\":\"$role\"}" | jq -r .code)"
  api "${token[$who]}" POST /v1/invitations/accept "$(jq -nc --arg code "$code" '{code: $code}')" >/dev/null
  echo "$who joined as $role"
done

now="$(date +%s)"
ago() { echo $(((now - $1 * 3600) * 1000)); }
days_ago() { ago $(($1 * 24)); }

# put WHO ID HOURS_AGO FIELDS: a record as its author wrote it that long
# ago, FIELDS being a JSON object.
put() {
  local millis ops
  millis="$(ago "$3")"
  ops="$(jq -nc --arg record "$2" --argjson fields "$4" --arg space "$space" \
    --arg stamp "$(printf '%012x' "$millis")" \
    --arg device "$(printf '%016x' "$(printf '%s' "$2" | cksum | cut -d ' ' -f 1)")" '
    def pad: tostring | "00000000"[length:] + .;
    $fields | to_entries | to_entries
    | map({record: $record, stamp: "\($stamp)-\(.key | pad)-\($device)", op: "set", field: .value.key, value: .value.value})
    | {space: $space, cursor: 0, ops: .}')"
  api "${token[$1]}" POST /v1/sync "$ops" >/dev/null
}

# The pin board.
note() {
  put "$2" "seed-note-$1" "$4" "$(jq -nc --arg text "$5" --arg author "$3" --argjson created "$(ago "$4")" \
    '{kind: "note", text: $text, author: $author, created: $created}')"
}
note 1 ada "Ada Lovelace" 70 "Der Schornsteinfeger kommt am Donnerstag zwischen 8 und 10 Uhr. Bitte den Keller freiräumen."
note 2 grace "Grace Hopper" 49 "WLAN für Gäste: steht im Haushandbuch."
note 3 alan "Alan Turing" 27 "Wer hat mein Fahrradschloss gesehen?"
note 4 katherine "Katherine Johnson" 20 "Ich brauche bis Freitag 5 Euro für den Klassenausflug!"
note 5 grace "Grace Hopper" 6 "Sonntag Brunch bei Oma Emmy, 11 Uhr. Wir bringen den Kuchen mit."
note 6 ada "Ada Lovelace" 1 "Die Spülmaschine ist repariert. Tabs sind im Schrank unter der Spüle, zweites Fach von links."

# The home: a flat on the ground floor and a cellar. Lengths are
# centimetres; a room's walls are numbered from its first corner, top wall
# first, clockwise.
room() { # ID NAME LEVEL LEFT TOP WIDTH DEPTH
  put ada "seed-room-$1" 2 "$(jq -nc --arg name "$2" --argjson level "$3" --argjson x "$4" --argjson y "$5" \
    --argjson w "$6" --argjson d "$7" \
    '{kind: "room", name: $name, level: $level, height: 250, outline: [[$x, $y], [$x + $w, $y], [$x + $w, $y + $d], [$x, $y + $d]]}')"
}
opening() { # ID ROOM TYPE WALL AT WIDTH
  put ada "seed-opening-$1" 2 "$(jq -nc --arg room "seed-room-$2" --arg type "$3" --argjson wall "$4" --argjson at "$5" \
    --argjson width "$6" '{kind: "opening", room: $room, type: $type, wall: $wall, at: $at, width: $width}')"
}
thing() { # ID ROOM SHAPE X Y WIDTH DEPTH HEIGHT TURN [NAME]
  put grace "seed-thing-$1" 2 "$(jq -nc --arg room "seed-room-$2" --arg shape "$3" --argjson x "$4" --argjson y "$5" \
    --argjson w "$6" --argjson d "$7" --argjson h "$8" --argjson turn "$9" --arg name "${10:-}" \
    '{kind: "furniture", room: $room, shape: $shape, name: $name, x: $x, y: $y, width: $w, depth: $d, height: $h, turn: $turn}')"
}
room hall "Flur" 0 0 0 200 700
room living "Wohnzimmer" 0 200 0 500 400
room kitchen "Küche" 0 200 400 300 300
room bath "Bad" 0 500 400 200 300
room bedroom "Schlafzimmer" 0 700 0 400 400
room kids "Kinderzimmer" 0 700 400 400 300
room cellar "Keller" -1 0 0 500 400

opening front hall door 2 100 100
opening hall-living hall door 1 200 90
opening hall-kitchen hall door 1 550 90
opening living-w1 living window 0 150 160
opening living-w2 living window 0 380 120
opening living-bedroom living door 1 300 90
opening kitchen-w kitchen window 2 150 120
opening kitchen-bath kitchen door 1 220 80
opening bath-w bath window 2 100 80
opening bedroom-w1 bedroom window 0 200 140
opening bedroom-w2 bedroom window 1 200 120
opening kids-w kids window 2 200 140
opening kids-bedroom kids door 0 330 90
opening cellar-door cellar door 3 200 90

thing sofa living sofa 450 340 200 90 80 180 "Omas Sofa"
thing coffee living table 450 220 110 60 45 0 "Couchtisch"
thing tv living tv 450 25 120 40 50 0
thing plant living plant 670 35 40 40 100 0
thing armchair living armchair 255 150 80 80 80 90
thing fridge kitchen fridge 235 435 60 65 180 0
thing stove kitchen stove 300 432 60 60 90 0
thing dishwasher kitchen dishwasher 362 432 60 60 85 0
thing sink kitchen sink 424 425 60 45 85 0
thing table kitchen table 320 600 140 80 75 0 "Esstisch"
thing tub bath tub 612 440 170 75 55 0
thing toilet bath toilet 530 650 40 65 40 0
thing basin bath sink 675 640 60 45 85 90
thing bed bedroom bed 900 105 160 200 50 0
thing wardrobe bedroom wardrobe 1065 310 150 60 200 90
thing dresser bedroom dresser 760 370 100 45 85 0
thing kidbed kids single_bed 750 560 90 200 50 0
thing desk kids desk 1020 440 140 70 75 0
thing shelf kids shelf 1080 600 80 30 180 90
thing washer cellar washer 40 40 60 60 85 0
thing boxes cellar box 420 60 120 80 60 0 "Umzugskisten"
thing cellarshelf cellar shelf 250 380 200 35 180 0 "Vorratsregal"

# Jobs that come round again: one never done, one overdue, one coming up.
job() { # ID NAME EVERY_DAYS DONE_DAYS_AGO ROOM NOTE
  local done=null
  [ -n "$4" ] && done="$(days_ago "$4")"
  put ada "seed-job-$1" 3 "$(jq -nc --arg name "$2" --argjson every "$3" --argjson done "$done" \
    --arg room "${5:+seed-room-$5}" --arg note "${6:-}" \
    '{kind: "maintenance", name: $name, every_days: $every, done: $done, room: $room, note: $note}')"
}
job filter "Filter der Dunstabzugshaube wechseln" 90 "" kitchen "Aktivkohlefilter, liegen im Vorratsregal."
job smoke "Rauchmelder prüfen" 30 40 "" "Testknopf drücken, bis es piept."
job washer "Waschmaschine entkalken" 60 55 cellar
job boiler "Heizung warten lassen" 365 300 cellar "Firma Wärme & Co., Vertrag im Ordner Haus."
job windows "Fenster putzen" 120 20

# Meters with a few readings each.
meter() { # ID NAME UNIT NUMBER
  put ada "seed-meter-$1" 3 "$(jq -nc --arg name "$2" --arg unit "$3" --arg number "$4" \
    '{kind: "meter", name: $name, unit: $unit, number: $number}')"
}
reading() { # METER DAYS_AGO VALUE
  put grace "seed-reading-$1-$2" 3 "$(jq -nc --arg meter "seed-meter-$1" --argjson at "$(days_ago "$2")" \
    --argjson value "$3" '{kind: "reading", meter: $meter, at: $at, value: $value}')"
}
meter power "Strom" "kWh" "1ESY 1160 5512"
meter water "Wasser" "m³" "W-48 221 907"
meter gas "Gas" "m³" "G4-7730145"
reading power 92 18240; reading power 61 18532; reading power 30 18811; reading power 2 19096
reading water 92 412.6; reading water 30 431.9; reading water 2 440.2
reading gas 61 6021.4; reading gas 2 6188.0

# The house manual.
manual() { # ID TOPIC TITLE TEXT [NETWORK PASSWORD]
  put ada "seed-manual-$1" 3 "$(jq -nc --arg topic "$2" --arg title "$3" --arg text "$4" --arg network "${5:-}" \
    --arg password "${6:-}" '{kind: "manual", topic: $topic, title: $title, text: $text, network: $network, password: $password}')"
}
manual emergency emergency "Notruf und Nachbarn" "Feuerwehr und Rettung 112, Polizei 110, Giftnotruf 030 19240. Frau Noether von nebenan hat einen Schlüssel."
manual wifi wifi "WLAN für Gäste" "Reicht bis in den Garten." "Lovelace-Gast" "kaffee;und:kuchen"
manual water water "Haupthahn" "Im Keller links neben der Tür, der rote Hebel. Quer zur Leitung ist zu."
manual power power "Sicherungskasten" "Im Flur hinter dem Spiegel. Küche und Bad haben eigene Sicherungen, der FI-Schalter ist ganz links."
manual heating heating "Heizung entlüften" "Vierkantschlüssel liegt im Sicherungskasten. Erst entlüften, dann im Keller Wasser nachfüllen bis 1,5 bar."
manual waste waste "Müllabfuhr" "Restmüll montags in geraden Wochen, Papier am ersten Donnerstag, Gelbe Tonne freitags."

# What is stored where. Best-before days count from today.
box() { # ID NAME PLACE
  put grace "seed-box-$1" 2 "$(jq -nc --arg name "$2" --arg place "$3" '{kind: "box", name: $name, place: $place}')"
}
box xmas "Weihnachtsdeko" seed-thing-boxes
box tools "Werkzeugkiste" seed-thing-boxes
box pharmacy "Hausapotheke" seed-thing-dresser
box lego "Lego" seed-thing-shelf

item() { # ID NAME PLACE QUANTITY UNIT MINIMUM [BEST_BEFORE_IN_DAYS [BARCODE [NOTE]]]
  local best=""
  [ -n "${7:-}" ] && best=$(date -u -d "+$7 days" +%F)
  put grace "seed-item-$1" 2 "$(jq -nc --arg name "$2" --arg place "$3" --arg unit "$5" --argjson minimum "$6" \
    --arg best "$best" --arg barcode "${8:-}" --arg note "${9:-}" \
    '{kind: "item", name: $name, place: $place, unit: $unit, minimum: $minimum, best_before: $best, barcode: $barcode, note: $note}')"
  put grace "seed-stock-$1" 2 "$(jq -nc --arg item "seed-item-$1" --argjson change "$4" --argjson at "$(ago 2)" \
    '{kind: "stock", item: $item, change: $change, at: $at}')"
}
item milk "Milch" seed-thing-fridge 1 l 2 2
item yoghurt "Joghurt" seed-thing-fridge 4 "" 0 -1
item butter "Butter" seed-thing-fridge 1 "" 1 12
item eggs "Eier" seed-thing-fridge 6 "" 6 9
item pasta "Nudeln" seed-thing-cellarshelf 3 Packung 2 240
item rice "Reis" seed-thing-cellarshelf 1 kg 2 300
item tomatoes "Gehackte Tomaten" seed-thing-cellarshelf 6 Dose 4 500
item flour "Mehl" seed-thing-cellarshelf 2 kg 1 120
item coffee "Kaffee" seed-thing-cellarshelf 1 Packung 2 200 4012345000018
item ibuprofen "Ibuprofen 400" seed-box-pharmacy 1 Packung 1 -20
item plasters "Pflaster" seed-box-pharmacy 1 Packung 0
item thermometer "Fieberthermometer" seed-box-pharmacy 1 "" 0
item drill "Bohrmaschine" seed-box-tools 1 "" 0 "" "" "Bohrer liegen im kleinen Koffer daneben."
item screwdriver "Akkuschrauber" seed-box-tools 1 "" 0 "" "" "Akku lädt im Flur."
item lights "Lichterkette" seed-box-xmas 3 "" 0
item baubles "Christbaumkugeln" seed-box-xmas 24 "" 0
item firestation "Lego Feuerwache" seed-box-lego 1 "" 0
item umbrella "Regenschirm" "" 2 "" 0

api "$ada" GET /v1/households | jq -r --arg id "$id" \
  '.households[] | select(.id == $id) | "\(.name): " + ([.members[] | "\(.name) (\(.role))"] | join(", "))'
echo "the board, the home's plan, its jobs, meters, manual and inventory are filled"
