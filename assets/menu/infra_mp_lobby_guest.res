#base "infra_mp_lobby.res"

"infra_mp_lobby_guest.res"
{
	"list"
	{
		"ControlName"		"CINFRAMenuItemList"
		"xpos"		"500"
		"ypos"		"138"
		"zpos"		"0"
		"wide"		"340"
		"tall"		"160"

		"copy_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"Copy code"
			"command"		"coop_copy"
			"listposition"		"0"
		}

		"rejoin_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"Rejoin game"
			"command"		"coop_rejoin"
			"listposition"		"1"
		}

		"outfit_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"Outfit"
			"command"		"coop_outfit"
			"listposition"		"2"
		}

		"back_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"Leave room"
			"command"		"coop_leave"
			"listposition"		"3"
		}
	}
}
