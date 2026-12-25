#base "bases/infra_menu_main.res"

"infra_mp_play.res"
{
	"list"
	{
		"ControlName"		"CINFRAMenuItemList"
		"xpos"				"345"
		"ypos"				"250"
		"zpos"				"0"
		"wide"				"200"
		"tall"				"120"

		"story_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"			"Story mode"
			"command"			"coop_story"
			"listposition"		"0"
		}

		"coop_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"			"Multiplayer"
			"command"			"coop"
			"listposition"		"1"
		}

		"back_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"			"#GameUI_Back"
			"command"			"switchscreen scripts/screens/infra_menu_main.res"
			"listposition"		"2"
		}
	}
}
