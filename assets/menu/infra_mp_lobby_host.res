#base "infra_mp_lobby.res"

"infra_mp_lobby_host.res"
{
	"list"
	{
		"ControlName"		"CINFRAMenuItemList"
		"xpos"		"500"
		"ypos"		"138"
		"zpos"		"0"
		"wide"		"340"
		"tall"		"240"

		"copy_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"Copy code"
			"command"		"coop_copy"
			"listposition"		"0"
		}

		"continue_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"#infra_menu_continue"
			"command"		"coop_continue"
			"listposition"		"1"
		}

		"load_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"Load co-op save"
			"command"		"coop_load"
			"listposition"		"2"
		}

		"new_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"#infra_menu_new_game"
			"command"		"coop_new"
			"listposition"		"3"
		}

		"outfit_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"Outfit"
			"command"		"coop_outfit"
			"listposition"		"4"
		}

		"back_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"Leave room"
			"command"		"coop_leave"
			"listposition"		"5"
		}
	}

	"status"
	{
		"ypos"					"388"
		"tall"					"80"
	}
}
