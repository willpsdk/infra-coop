//*****************************************************************************
// mp_coop.nut -- INFRA multiplayer helper
//
// Loaded from mapspawn.nut, which the engine runs on every map load and
// transition, so this comes up by itself on every map.
//
// What it does:
//   * watches for players joining (the second one connects long after the
//     map has loaded, so a one-shot pass at map start would never see him)
//   * nudges every player after the first away from the shared spawn point,
//     because INFRA maps carry a single info_player_start and everyone
//     materialises inside everyone else
//   * prints what it sees, which is the only way to inspect server state
//     here -- VScript is server-side and has no access to the client
//
// The VM dies with the map: every function here evaporates on a map change
// and is recreated by the next mapspawn.nut. Do not keep state across maps.
//
// Console:
//     script MP_Status()      list the players the server can see
//     script MP_Spread()      re-run the spacing pass by hand
//     script MP_Verbose(true) chatty ticks
//     script MP_Turn(2, 90)   test server-side angles
//     script MP_Show(1)       test model visibility
//     script MP_Watch(80)     log where the server thinks everyone is
//
// Beware: the console splits commands on ';' before the command sees its
// arguments, so only single-expression calls work from there.
//
// This is Squirrel 2 as shipped in the Portal 2 branch. It has no '<=>'
// operator, and Vector does not reliably overload '*', so everything below
// sticks to plain arithmetic on components.
//*****************************************************************************

MP_TICK          <- 0.5;    // seconds between polls
MP_SPREAD_RADIUS <- 48.0;   // how far apart to place players, in units
MP_SETTLE_DELAY  <- 0.3;    // let the spawn finish before moving anyone
MP_PROBE_UP      <- 74.0;   // probe height: just over a standing player's head
MP_FLOOR_DROP    <- 96.0;   // how far below the spawn we will look for a floor
MP_STAND         <- 72.0;   // standing hull height, the headroom a body needs
MP_LEDGE         <- 32.0;   // a floor this much above us is a ledge, not our room

// Eight directions to try, in order. Diagonals are unit-length by hand: this
// Squirrel has sin/cos but there is no reason to spend them on eight constants.
MP_DIRS <- [
    [ 1.0,  0.0], [-1.0,  0.0], [ 0.0,  1.0], [ 0.0, -1.0],
    [ 0.707,  0.707], [-0.707,  0.707], [ 0.707, -0.707], [-0.707, -0.707]
];

MP_roster  <- [];           // sorted player handles from the last poll
MP_revision <- 0;           // invalidate delayed passes when a slot changes
MP_count   <- 0;            // rotate probe directions on each placement attempt
MP_verbose <- false;
MP_started <- false;
MP_ticks   <- 0;


function MP_Log(msg)
{
    printl("[mp_coop] " + msg);
}

function MP_World()
{
    // mapspawn.nut can run before the entity list exists -- on transitions
    // this throws rather than returning null.
    // 'Entities' is missing from the root table entirely at that point, and
    // reading a root slot that does not exist is NOT catchable here -- the
    // error escapes try/catch and kills the whole include. Ask first.
    if (!("Entities" in getroottable()))
        return null;
    try
    {
        return Entities.FindByClassname(null, "worldspawn");
    }
    catch (err)
    {
        return null;
    }
}

// Players in entindex order. FindByClassname promises no order and this
// Squirrel has no '<=>', so do an explicit insertion sort.
function MP_Players()
{
    local found = [];
    local e = null;
    while ((e = Entities.FindByClassname(e, "player")) != null)
    {
        local idx = e.entindex();
        local at = found.len();
        for (local i = 0; i < found.len(); i++)
        {
            if (idx < found[i].entindex())
            {
                at = i;
                break;
            }
        }
        found.insert(at, e);
    }
    return found;
}

function MP_Vec(v)
{
    return v.x.tointeger() + " " + v.y.tointeger() + " " + v.z.tointeger();
}

function MP_Status()
{
    local players = MP_Players();
    MP_Log("map " + GetMapName() + ", " + players.len() + " player(s), "
         + MP_ticks + " ticks so far");
    for (local i = 0; i < players.len(); i++)
    {
        local p = players[i];
        MP_Log("  #" + p.entindex()
             + "  model " + p.GetModelName()
             + "  at " + MP_Vec(p.GetOrigin()));
    }
    return players.len();
}

// TraceLine(from, to, entToIgnore) -> fraction of the way it got, 1.0 when
// nothing was in the way. Two things about the one INFRA ships
// (server.dll 0x10252020) decide how it is used below:
//
//   * it traces against MASK_NPCWORLDSTATIC, so it is the world and static
//     props that stop it -- but a player body still counts as solid;
//   * when the trace STARTS inside something solid it returns 1.0, the same
//     answer as a clear line. A probe begun inside a wall therefore reports
//     "all clear" and would send us straight into it.
//
// So every probe here starts in open air: the horizontal one just above the
// heads of two players standing in the same spot, the vertical ones out at
// the candidate, where no body is.
function MP_Hit(from, to, ignore)
{
    return TraceLine(from, to, ignore);
}

// Look for somewhere to stand, MP_SPREAD_RADIUS away from where the player
// is now. Returns a Vector, or null when every direction is blocked -- and
// null means leave him be. Two bodies in one spot is awkward; a body inside
// the ceiling, which is where the blind offset used to put him, is worse.
function MP_FindSpot(player, slot)
{
    local here = player.GetOrigin();
    local top  = here.z + MP_PROBE_UP;

    for (local i = 0; i < MP_DIRS.len(); i++)
    {
        // Start from a different direction per slot, so a third and a fourth
        // player do not all queue up in the same corner.
        local d  = (slot + i) % MP_DIRS.len();
        local px = here.x + MP_DIRS[d][0] * MP_SPREAD_RADIUS;
        local py = here.y + MP_DIRS[d][1] * MP_SPREAD_RADIUS;

        // 1. Is there a wall between us? Probed over the heads, where the
        //    two overlapping bodies cannot be mistaken for one.
        if (MP_Hit(Vector(here.x, here.y, top), Vector(px, py, top), player) < 0.99)
            continue;

        // 2. Is there a floor to land on? Straight down from the probe.
        local reach = MP_PROBE_UP + MP_FLOOR_DROP;
        local f = MP_Hit(Vector(px, py, top),
                         Vector(px, py, here.z - MP_FLOOR_DROP), player);
        if (f > 0.999)
            continue;                       // open air all the way down
        local floor_z = top - f * reach;
        if (floor_z > here.z + MP_LEDGE)
            continue;                       // a ledge overhead, not our room

        // 3. Is there room to stand up once he is there?
        if (MP_Hit(Vector(px, py, floor_z + 8.0),
                   Vector(px, py, floor_z + MP_STAND), player) < 0.99)
            continue;

        return Vector(px, py, floor_z + 1.0);
    }
    return null;
}

// Move one player off the shared spawn point onto a spot that was traced
// clear.
function MP_Place(player, slot)
{
    local spot = MP_FindSpot(player, slot);
    if (spot == null)
    {
        MP_Log("nowhere clear to put #" + player.entindex()
             + " -- leaving him where he is");
        return false;
    }
    try
    {
        player.SetOrigin(spot);
        MP_Log("moved #" + player.entindex() + " to " + MP_Vec(spot));
        return true;
    }
    catch (err)
    {
        MP_Log("could not move #" + player.entindex() + ": " + err);
        return false;
    }
}

// Compare handles, since a reconnect can reuse a slot between two polls.
function MP_SameRoster(players)
{
    if (players.len() != MP_roster.len())
        return false;

    for (local i = 0; i < players.len(); i++)
        if (players[i] != MP_roster[i])
            return false;

    return true;
}

function MP_Overlaps(players, i)
{
    local a = players[i].GetOrigin();
    for (local j = 0; j < i; j++)
    {
        local b = players[j].GetOrigin();
        local dx = a.x - b.x;
        local dy = a.y - b.y;
        local dz = a.z - b.z;

        if (dx * dx + dy * dy + dz * dz < 32.0 * 32.0)
            return true;
    }
    return false;
}

function MP_Separate(players)
{
    local moved = 0;
    for (local i = 1; i < players.len(); i++)
    {
        if (!MP_Overlaps(players, i))
            continue;

        MP_count = MP_count + 1;
        if (MP_Place(players[i], MP_count))
            moved = moved + 1;
    }
    return moved;
}

function MP_DelayPass(name, delay)
{
    local w = MP_World();
    if (w != null)
    {
        local code = name + "(" + MP_revision + ")";
        EntFireByHandle(w, "RunScriptCode", code, delay, null, null);
    }
}

function MP_Spread()
{
    local players = MP_Players();
    if (players.len() < 2)
        return 0;

    local moved = MP_Separate(players);
    MP_DelayPass("MP_Unstick", 1.5);
    return moved;
}

function MP_AutoSpread(revision)
{
    if (revision == MP_revision && MP_SameRoster(MP_Players()))
        MP_Spread();
}

function MP_Unstick(revision)
{
    local players = MP_Players();
    if (revision != MP_revision || !MP_SameRoster(players))
        return 0;

    local fixed = MP_Separate(players);
    if (MP_verbose)
        MP_Status();
    return fixed;
}

// Manual rendering diagnostic. Never override map visibility on join.
function MP_ShowOne(p)
{
    EntFireByHandle(p, "EnableDraw", "", 0, null, null);
    EntFireByHandle(p, "AddOutput", "rendermode 0", 0, null, null);
    EntFireByHandle(p, "Alpha", "255", 0, null, null);
    MP_Log("told #" + p.entindex() + " to draw itself");
}

// script MP_Show(1)  -- by hand, for one player
function MP_Show(idx)
{
    local players = MP_Players();
    for (local i = 0; i < players.len(); i++)
    {
        if (players[i].entindex() == idx)
        {
            MP_ShowOne(players[i]);
            return true;
        }
    }
    MP_Log("no player #" + idx);
    return false;
}

// Manual server-side angles test.
function MP_Turn(idx, yaw)
{
    local players = MP_Players();
    for (local i = 0; i < players.len(); i++)
    {
        if (players[i].entindex() != idx)
            continue;
        players[i].SetAngles(0, yaw, 0);
        MP_Log("set #" + idx + " yaw to " + yaw
             + " (now " + MP_Vec(players[i].GetAngles()) + ")");
        return true;
    }
    MP_Log("no player #" + idx);
    return false;
}

// Sample where the server itself thinks everyone is.
//
//     script MP_Watch(80)
//
// The argument is how many samples to take, one every MP_WATCH_STEP
// seconds.  Run it on the host while the other player walks in a straight
// line, then read the numbers out of console.log.
//
// The question it settles: a remote body is thrown sideways and snapped
// back while it walks, yet its yaw -- which travels in the same packets --
// is perfectly smooth.  So either the server's own idea of the position
// already wobbles, and the cause is in movement or collision, or it does
// not, and the cause is on the client.  Guessing between those two has
// cost enough time.
//
// Decimals matter here: a wobble of a couple of units is invisible in the
// integers MP_Vec prints.
MP_WATCH_STEP  <- 0.05;
MP_watch_left  <- 0;
MP_watch_tick  <- 0;

function MP_Watch(samples)
{
    MP_watch_left = samples;
    MP_watch_tick = 0;
    MP_Log("watch: " + samples + " samples, one every " + MP_WATCH_STEP + "s");
    MP_WatchStep();
    return samples;
}

function MP_WatchStep()
{
    local players = MP_Players();
    local line = "watch " + MP_watch_tick;
    for (local i = 0; i < players.len(); i++)
    {
        local o = players[i].GetOrigin();
        local a = players[i].GetAngles();
        line = line + "  #" + players[i].entindex()
             + " " + o.x + " " + o.y + " " + o.z
             + " yaw " + a.y;
    }
    MP_Log(line + " time " + Time());

    MP_watch_tick = MP_watch_tick + 1;
    MP_watch_left = MP_watch_left - 1;
    if (MP_watch_left <= 0)
    {
        MP_Log("watch: done");
        return 0;
    }
    local w = MP_World();
    if (w != null)
        EntFireByHandle(w, "RunScriptCode", "MP_WatchStep()", MP_WATCH_STEP, null, null);
    return MP_watch_left;
}

function MP_Tick()
{
    MP_ticks = MP_ticks + 1;
    local players = MP_Players();

    if (!MP_SameRoster(players))
    {
        local newHost = players.len() > 0 && players[0].entindex() == 1
            && (MP_roster.len() == 0 || MP_roster[0] != players[0]);
        MP_roster = players;
        MP_revision = MP_revision + 1;
        MP_Log("roster changed: " + players.len() + " player(s)");

        if (players.len() > 1)
            MP_DelayPass("MP_AutoSpread", MP_SETTLE_DELAY);

        if (newHost)
            MP_Net();
    }
    else if (MP_verbose)
    {
        MP_Log("tick " + MP_ticks + ": " + players.len() + " player(s)");
    }

    MP_Schedule();
}

// Reschedule ourselves. There is no timer binding and no logic_script entity
// on INFRA maps, so a delayed RunScriptCode on worldspawn is the timer.
function MP_Schedule()
{
    local w = MP_World();
    if (w == null)
    {
        MP_Log("no worldspawn -- cannot schedule, stopping");
        return;
    }
    EntFireByHandle(w, "RunScriptCode", "MP_Tick()", MP_TICK, null, null);
}

function MP_Verbose(on)
{
    MP_verbose = on;
    MP_Log("verbose = " + MP_verbose);
    return MP_verbose;
}

// SendToConsole needs the listen host. At mapspawn it silently drops every
// command from the script's perspective ("Cannot execute ... no player").
MP_NET <- [
    "sv_maxupdaterate 66",
    "sv_minupdaterate 20",
    "sv_maxcmdrate 66",
    "sv_maxrate 0",
    "sv_minrate 30000",
];

function MP_Net()
{
    for (local i = 0; i < MP_NET.len(); i++)
        SendToConsole(MP_NET[i]);
    if (MP_verbose)
        MP_Log("requested server rates; run mp_net_status to verify");
}

function MP_Start()
{
    if (MP_started)
        return;
    MP_started = true;
    try
    {
        local w = MP_World();
        if (w == null)
        {
            if (MP_verbose)
                MP_Log("no worldspawn in this script context");
            return;
        }
        MP_Schedule();
    }
    catch (err)
    {
        MP_Log("startup failed: " + err);
    }
}

MP_Start();
