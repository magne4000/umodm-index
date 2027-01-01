class CHero extends CActor
{
	private var strength : float;	default strength = 1.0;

	event OnSpawned( data : SData )
	{
		var i : int;

		super.OnSpawned( data );
		strength = 6;
	}

}
