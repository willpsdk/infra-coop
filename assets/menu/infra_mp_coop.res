#base "bases/infra_menu_main.res"

"infra_mp_coop.res"
{
	"list"
	{
		"ControlName"		"CINFRAMenuItemList"
		"xpos"		"325"
		"ypos"		"250"
		"zpos"		"0"
		"wide"		"240"
		"tall"		"160"

		"create_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"Create room"
			"command"		"coop_create"
			"listposition"		"0"
		}

		"join_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"Join with code"
			"command"		"coop_enter"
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
			"labelText"		"#GameUI_Back"
			"command"		"play"
			"listposition"		"3"
		}
	}

	"status"
	{
		"ControlName"			"Label"
		"xpos"					"95"
		"ypos"					"430"
		"zpos"					"-1"
		"wide"					"700"
		"tall"					"40"
		"textAlignment"			"center"
		"font"					"MenuLarge"
		"labelText"				""
		"noshortcutsyntax"		"1"
	}
}
