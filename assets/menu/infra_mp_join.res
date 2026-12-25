"infra_mp_join.res"
{
	"background"
	{
		"ControlName"			"Panel"
		"xpos"					"0"
		"ypos"					"0"
		"zpos"					"-3"
		"wide"					"890"
		"tall"					"490"
		"paintBackground"		"1"
		"bgColor_override"		"70 70 70 1"
	}

	"title"
	{
		"ControlName"			"Label"
		"xpos"					"95"
		"ypos"					"60"
		"zpos"					"-1"
		"wide"					"700"
		"tall"					"44"
		"textAlignment"			"center"
		"font"					"MenuLargeLight"
		"labelText"				"JOIN WITH CODE"
		"noshortcutsyntax"		"1"
	}

	"title_line"
	{
		"ControlName"			"Panel"
		"xpos"					"245"
		"ypos"					"112"
		"zpos"					"-2"
		"wide"					"400"
		"tall"					"1"
		"paintBackground"		"1"
		"bgColor_override"		"150 150 150 255"
	}

	"code_background"
	{
		"ControlName"			"Panel"
		"xpos"					"245"
		"ypos"					"140"
		"zpos"					"-2"
		"wide"					"400"
		"tall"					"70"
		"paintBackground"		"1"
		"bgColor_override"		"25 25 25 255"
	}

	"code"
	{
		"ControlName"			"Label"
		"xpos"					"245"
		"ypos"					"140"
		"zpos"					"-1"
		"wide"					"400"
		"tall"					"70"
		"textAlignment"			"center"
		"font"					"MenuLargeLight"
		"labelText"				"_  _  _  _  _  _"
		"noshortcutsyntax"		"1"
	}

	"status"
	{
		"ControlName"			"Label"
		"xpos"					"95"
		"ypos"					"220"
		"zpos"					"-1"
		"wide"					"700"
		"tall"					"40"
		"textAlignment"			"center"
		"font"					"MenuLarge"
		"labelText"				""
		"noshortcutsyntax"		"1"
	}

	"list"
	{
		"ControlName"		"CINFRAMenuItemList"
		"xpos"		"325"
		"ypos"		"285"
		"zpos"		"0"
		"wide"		"240"
		"tall"		"120"

		"join_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"Join"
			"command"		"coop_join"
			"listposition"		"0"
		}

		"paste_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"Paste code"
			"command"		"coop_paste"
			"listposition"		"1"
		}

		"back_button"
		{
			"ControlName"		"CINFRAMenuItemButton"
			"labelText"		"#GameUI_Back"
			"command"		"coop"
			"listposition"		"2"
		}
	}
}
