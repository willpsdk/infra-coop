// Run from the repository root with the standalone Squirrel interpreter.
function printl(line) { print(line + "\n"); }
function GetMapName() { return "test"; }
commands <- [];
function SendToConsole(command) { commands.append(command); }
Entities <- {
    function FindByClassname(previous, name)
    {
        if (name == "worldspawn")
            return true;
        if (online.len() == 0)
            return null;
        if (previous == null)
            return online[online.len() - 1];
        if (previous != host)
            return host;
        return null;
    }
};
pending <- [];
function EntFireByHandle(world, input, code, delay, activator, caller)
{
    assert(input == "RunScriptCode");
    pending.append(code);
}
dofile("scripts/mp_coop.nut");
assert(commands.len() == 0 && pending.len() == 1);

function Player(slot, x)
{
    return {
        entindex = function() { return slot; },
        GetOrigin = function() { return { x = x, y = 0, z = 0 }; }
    };
}

host <- Player(1, 0);
guest <- Player(2, 0);
online <- [];
moved <- [];

MP_Schedule = function() {};
MP_Status = function() { throw "unexpected diagnostic"; };
MP_Place = function(player, slot)
{
    moved.append(player);
    return true;
};

function RunNext()
{
    local code = pending[0];
    pending.remove(0);
    compilestring(code)();
}

RunNext();
assert(commands.len() == 0);
online = [host];
MP_Tick();
assert(commands.len() == MP_NET.len() && commands.len() > 0);
assert(pending.len() == 0);
online = [host, guest];
MP_Tick();
MP_Tick();
assert(pending.len() == 1);
RunNext();
assert(moved.len() == 1 && moved[0] == guest);

// The previous guest's retry must leave the new occupant alone.
local replacement = Player(2, 0);
online = [host, replacement];
RunNext();
assert(moved.len() == 1);
MP_Tick();
RunNext();
assert(moved.len() == 2 && moved[1] == replacement);

online = [host];
MP_Tick();
online = [host, replacement];
MP_Tick();
RunNext();
assert(moved.len() == 2);
RunNext();
assert(moved.len() == 3);
RunNext();
assert(moved.len() == 4);

online = [host, Player(2, 100)];
MP_Tick();
RunNext();
RunNext();
assert(moved.len() == 4 && pending.len() == 0);
assert(commands.len() == MP_NET.len());
printl("spawn tests passed");
