# INFRA Coop Mapping Resource

here is the custom fgd for it which contains some useful classes in the entity tool for coop mapping.

if you don't know how to setup Hammer++ for INFRA read and follow this guide. Its way better than the shitty Hammer that is included within the game files!

https://stalburg.net/INFRA/Mapping:Setting_up_Hammer%2B%2B

## Custom Classes:

info_player_start_1 (this is 1-4 since the mod can have 4 players). its just like the info_player_start but it is for specific players.

infra_coop_radio_signal

like the infra phone signal it can change how strong this signal is of the radio:
1 - Strong, can hear people easily
2 - A bit of static but still can be heard
3 - A lot of static and mostly audible
4 - mostly static and a tad bit audible

this can also set phone bars.

infra_coop_button

1: Locked until its co-op rule is met
2: Rules: hold together, press together, everyone nearby, one player only
3: Linked button pairs it with a second button
4: Hold time, press delay, time window, radius and player set the timing and range